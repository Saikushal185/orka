use crate::{context_sharing, db, governance, selective_sharing, sync};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

pub(crate) const CONTEXT_LIMIT: &str = "503: Memory consolidation pending: jev_context_limit";
pub(crate) const LOCAL_REVIEW: &str =
    "409: This memory exceeds the service's consolidation limit. Review the queued snapshot.";

pub(crate) fn learned(path: &str, resource: &Value) -> bool {
    matches!(
        path,
        "/v2/sync/push" | context_sharing::QUEUE_PATH | selective_sharing::QUEUE_PATH
    ) && resource["kind"] == "memory"
        && resource["deleted"] != true
        && !governance::protected(resource)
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
    db.execute(
        "UPDATE outbox SET error=? WHERE project=? AND id=?",
        params![
            selective_sharing::OWNER_DECISION_PENDING,
            queued["project"].as_str(),
            queued["id"].as_str()
        ],
    )
    .map_err(|e| e.to_string())?;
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
    let requests = if !pending {
        Value::Null
    } else if project["governed"] == true {
        db::get(db, &format!("governance:{id}"))?["requests"].clone()
    } else {
        // Ungoverned pulls omit requests. Only ask for summaries while there is an actual pending review.
        match sync::api_as(
            owner,
            "POST",
            "/v2/governance/action",
            Some(&json!({"action":"requests","input":{"projectId":id}})),
        )
        .await
        {
            Ok(requests) => requests,
            Err(error) if error.starts_with("403:") || error.starts_with("404:") => Value::Null,
            Err(error) => return Err(error),
        }
    };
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
        let authorized = selective_sharing::authorized_origin(db, queued)?
            .ok_or("Selected share authorization no longer matches this snapshot")?;
        return sync::api_at(
            owner,
            &authorized,
            "POST",
            "/v2/sharing/selected?memoryDecision=1",
            Some(&queued["value"]),
        )
        .await;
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
        if receipt["requestId"] != queued["id"]
            || receipt["payloadHash"] != db::digest(queued["value"].to_string().as_bytes())
        {
            return Err("Selected share differs from the queued memory.".into());
        }
        receipt["status"] = json!("kept_local");
        receipt["result"] = json!({"status":"kept_local","draftId":draft_id});
        db::set(db, &key, &receipt)?;
    }
    Ok(draft_id.to_owned())
}
