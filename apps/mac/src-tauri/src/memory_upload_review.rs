use crate::{context_sharing, db, memory_upload, selective_sharing, sync};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

pub(crate) const CONTEXT_LIMIT: &str = "503: Memory consolidation pending: jev_context_limit";
pub(crate) const LOCAL_REVIEW: &str =
    "409: This memory exceeds the service's consolidation limit. Review the queued snapshot.";

pub(crate) fn learned(path: &str, resource: &Value) -> bool {
    matches!(
        path,
        "/v2/sync/push" | context_sharing::QUEUE_PATH | selective_sharing::QUEUE_PATH
    ) && memory_upload::learned(resource)
        && resource["deleted"] != true
}

pub(crate) fn held(queued: &Value) -> bool {
    learned(
        queued["path"].as_str().unwrap_or(""),
        &queued["value"]["resource"],
    ) && matches!(
        queued["error"].as_str(),
        Some(CONTEXT_LIMIT | LOCAL_REVIEW | selective_sharing::OWNER_DECISION_PENDING)
    )
}

/// Governance migrations must not replace a direct request after the user has
/// retried its frozen snapshot, or after its first opted-in dispatch might have committed.
pub(crate) fn preserve_direct(db: &Connection, row: &Value) -> db::Result<()> {
    if row["path"] == "/v2/sync/push" && learned("/v2/sync/push", &row["value"]["resource"]) {
        let id = row["id"].as_str().ok_or("Missing memory request")?;
        db::set(db, &format!("reviewed-memory-push:{id}"), &json!(true))?;
    }
    Ok(())
}

pub(crate) async fn supports(owner: &str, origin: &str) -> db::Result<bool> {
    match sync::api_at(owner, origin, "GET", "/v2/projects/capabilities", None).await {
        Ok(capabilities) => Ok(capabilities["memoryDecisionPush"] == 1),
        Err(error) if error.starts_with("404:") => Ok(false),
        Err(error) => Err(error),
    }
}

pub(crate) async fn push(
    owner: &str,
    origin: &str,
    change: &Value,
    supported: bool,
) -> db::Result<Value> {
    let path = if supported && learned("/v2/sync/push", &change["resource"]) {
        "/v2/sync/push?memoryDecision=1"
    } else {
        "/v2/sync/push"
    };
    sync::api_at(owner, origin, "POST", path, Some(change)).await
}

fn same_request(queued: &Value, request: &Value) -> bool {
    let change = &queued["value"];
    queued["id"].is_string()
        && queued["id"] == change["id"]
        && change["projectId"].is_string()
        && queued["project"] == change["projectId"]
        && change["resource"]["resourceId"].is_string()
        && learned(queued["path"].as_str().unwrap_or(""), &change["resource"])
        && request["decisionKind"] == "memory_conflict"
        && request["id"] == change["id"]
        && request["projectId"] == change["projectId"]
        && request["resourceId"] == change["resource"]["resourceId"]
}

pub(crate) fn record_pending(db: &Connection, queued: &Value, result: &Value) -> db::Result<()> {
    if result["status"] != "approval_required"
        || result["request"]["status"] != "pending"
        || !same_request(queued, &result["request"])
    {
        return Err(
            "The owner review differs from the queued memory. The original edit is preserved."
                .into(),
        );
    }
    let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
    let updated = tx
        .execute(
            "UPDATE outbox SET error=? WHERE project=? AND id=? AND value=?",
            params![
                selective_sharing::OWNER_DECISION_PENDING,
                queued["project"].as_str(),
                queued["id"].as_str(),
                queued["value"].to_string()
            ],
        )
        .map_err(|e| e.to_string())?;
    if updated == 0 && memory_upload::applies(queued) {
        // Capture can retire the in-flight change before its committed response arrives.
        let id = queued["id"].as_str().ok_or("Missing request")?;
        tx.execute("UPDATE drafts SET value=json_set(value,?1,'pending') WHERE project=?2 AND id=?3 AND json_extract(value,?1) IN ('unknown','checked')",
            params![format!("$.retiredMemoryUploads.\"{id}\".status"),queued["project"].as_str(),queued["value"]["contextDraft"].as_str()]).map_err(|e|e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn terminal_status<'a>(queued: &Value, requests: &'a Value) -> Option<&'a str> {
    let request = requests
        .as_array()?
        .iter()
        .find(|request| same_request(queued, request))?;
    match request["status"].as_str()? {
        status @ ("approved" | "rejected") => Some(status),
        _ => None,
    }
}

pub(crate) fn check_terminal(queued: &Value, result: &Value, status: &str) -> db::Result<()> {
    let receipt = if queued["path"] == selective_sharing::QUEUE_PATH {
        &result["receipt"]
    } else {
        result
    };
    if context_sharing::memory_outcome(queued, receipt)?.is_none()
        || receipt["memoryDecision"]["status"] != status
    {
        return Err(
            "The service has not confirmed the reviewed memory. The original edit is preserved."
                .into(),
        );
    }
    Ok(())
}

/// Keep held rows as ordering barriers, without consuming a send slot or uploading blobs.
pub(crate) async fn refresh_waiting(
    db: &Connection,
    owner: &str,
    project: &Value,
    queue: &mut [Value],
) -> db::Result<()> {
    let id = project["id"].as_str().ok_or("Missing project")?;
    let pending = queue
        .iter()
        .any(|row| held(row) && row["error"] == selective_sharing::OWNER_DECISION_PENDING);
    let archived = db::rows(db, "SELECT value FROM drafts WHERE project=? AND EXISTS (SELECT 1 FROM json_each(drafts.value,'$.retiredMemoryUploads') h WHERE json_extract(h.value,'$.status') IN ('unknown','pending'))",&[&id])?;
    let requests = if !pending && archived.is_empty() {
        Value::Null
    } else if project["governed"] == true {
        db::get(db, &format!("governance:{id}"))?["requests"].clone()
    } else {
        // Ungoverned pulls omit requests. Refresh only while a frozen submission needs a decision.
        let origin = db::get(db, "config")?;
        match selective_sharing::project_reviews(
            owner,
            origin["apiUrl"].as_str().ok_or("Choose a service")?,
            &project["id"],
        )
        .await
        {
            Ok(requests) => requests,
            Err(error) if error.starts_with("403:") || error.starts_with("404:") => Value::Null,
            Err(error) => return Err(error),
        }
    };
    if let Some(requests) = requests.as_array() {
        for snapshot in archived {
            let id = snapshot["id"].as_str().ok_or("Missing draft")?;
            let mut draft = snapshot.clone();
            if memory_upload::refresh(&mut draft, requests, false) {
                db.execute(
                    "UPDATE drafts SET value=? WHERE id=? AND project=? AND value=?",
                    params![
                        draft.to_string(),
                        id,
                        project["id"].as_str(),
                        snapshot.to_string()
                    ],
                )
                .map_err(|e| e.to_string())?;
            }
        }
    }
    for row in queue.iter_mut().filter(|row| held(row)) {
        if row["error"] == CONTEXT_LIMIT {
            // A previous desktop already received the definitive refusal.
            db.execute(
                "UPDATE outbox SET error=? WHERE id=? AND project=? AND error=?",
                params![LOCAL_REVIEW, row["id"].as_str(), id, CONTEXT_LIMIT],
            )
            .map_err(|e| e.to_string())?;
            row["error"] = json!(LOCAL_REVIEW);
        }
        if row["error"] == selective_sharing::OWNER_DECISION_PENDING {
            row["memoryDecisionStatus"] = json!(terminal_status(row, &requests));
        }
        row["waitForMemoryReview"] = json!(row["memoryDecisionStatus"].is_null());
    }
    Ok(())
}

/// Recover the original receipt only. Re-uploading blobs or falling back to a new
/// suggestion would be incorrect after an owner settled the frozen request.
pub(crate) async fn replay(
    db: &Connection,
    owner: &str,
    origin: &str,
    queued: &Value,
) -> db::Result<Value> {
    if queued["path"] == selective_sharing::QUEUE_PATH {
        return selective_sharing::replay_owner_decision(db, owner, queued).await;
    }
    if !supports(owner, origin).await? {
        return Err("Update the Orka service to recover the original owner decision.".into());
    }
    let change = context_sharing::wire_change(queued)?;
    push(owner, origin, &change, true).await
}

/// Preserve the submitted manifests independently of subsequent source-file edits. A
/// matching context draft retains its native-source metadata and remains manually reviewable.
pub(crate) fn keep_private(db: &Connection, queued: &Value) -> db::Result<String> {
    let project = queued["project"].as_str().ok_or("Missing project")?;
    let id = queued["id"].as_str().ok_or("Missing request")?;
    let resource = &queued["value"]["resource"];
    let existing = if let Some(id) = queued["value"]["contextDraft"].as_str() {
        db::rows(
            db,
            "SELECT value FROM drafts WHERE id=? AND project=?",
            &[&id, &project],
        )?
        .into_iter()
        .find(|d| {
            d["requestId"] == queued["id"]
                && d["submission"]["resource"] == *resource
                && d["status"] == "local"
        })
    } else {
        None
    };
    let mut draft = existing.unwrap_or_else(|| json!({"id":uuid::Uuid::new_v4().to_string(),"projectId":project,
        "createdAt":db::now(),"baseRevision":queued["value"]["baseRevision"],"resource":resource,"paths":[]}));
    draft["status"] = json!("local");
    draft["automaticSharing"] = json!(false);
    draft["conflictReview"] = json!(true);
    for key in ["requestId", "submission", "request"] {
        draft.as_object_mut().unwrap().remove(key);
    }
    let draft_id = draft["id"].as_str().ok_or("Missing draft")?;
    db::upsert(db, "drafts", draft_id, project, &draft)?;
    if queued["path"] == selective_sharing::QUEUE_PATH {
        let key = format!("selected-share:{id}");
        let mut receipt = db::get(db, &key)?;
        if selective_sharing::authorized_origin(db, queued)?.is_none() {
            return Err("Selected share differs from the queued memory.".into());
        }
        receipt["status"] = json!("kept_local");
        receipt["result"] = json!({"status":"kept_local","draftId":draft_id});
        db::set(db, &key, &receipt)?;
    }
    Ok(draft_id.to_owned())
}
