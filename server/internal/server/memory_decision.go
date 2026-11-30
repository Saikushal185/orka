package server

// Memory owner decisions share the governance inbox, project lock, blob retention,
// and receipts used by ordinary mutations. Both selectable documents are immutable.
const memoryConflict = "memory_conflict"

func memoryRequestHash(input Object) string {
	return Hash(Object{"projectId": input["projectId"], "change": input})
}

func memoryDecisionCurrent(request, policy, resource Object) bool {
	return request["status"] == "pending" && number(request["policyRevision"]) == number(policy["policyRevision"]) && number(request["baseRevision"]) == number(resource["revision"])
}

func memoryPending(request Object) Object {
	return Object{"status": "approval_required", "request": request}
}

func (s *Store) memoryVersion(q *Queries, project string, base, current, resource Object, body string) Object {
	data := []byte(body)
	if !q.Require(len(data) <= 1000000, 413, "Merged resource exceeds size limit") {
		return nil
	}
	hash := s.putBlob(q, project, data)
	q.Exec("insert into orka.blobs(project_id,hash,size) values($1,$2,$3) on conflict(project_id,hash) do update set created_at=now()", project, hash, len(data))
	first := object(array(resource["files"])[0])
	executable := first["executable"]
	currentFiles, baseFiles := array(current["files"]), array(base["files"])
	if len(currentFiles) > 0 && len(baseFiles) > 0 && field(baseFiles[0], "executable") == executable {
		executable = field(currentFiles[0], "executable")
	}
	return merge(resource, Object{"files": []any{merge(first, Object{"hash": hash, "size": len(data), "executable": executable})}})
}

func (s *Store) queueMemoryDecision(q *Queries, user string, input, policy, base, current, proposed Object, choice *MemoryOwnerDecision, suggest bool) Object {
	project := text(input["projectId"])
	keep := resourceInputOnly(current)
	if !flag(current["deleted"]) || choice.CurrentText != "" {
		template := current
		if flag(current["deleted"]) {
			template = proposed
		}
		keep = resourceInputOnly(s.memoryVersion(q, project, base, current, template, choice.CurrentText))
		if Hash(keep["files"]) != Hash(current["files"]) && proposed["contextSources"] != nil {
			// Either alternative may contain an uncontested edit from the uploader.
			keep["contextSources"] = proposed["contextSources"]
		}
	}
	take := resourceInputOnly(s.memoryVersion(q, project, base, current, proposed, choice.ProposedText))
	if q.err != nil {
		return nil
	}
	content := Object{"change": input, "resource": take, "keepResource": keep, "suggestion": suggest}
	preview := Hash(Object{"baseRevision": current["revision"], "policyRevision": policy["policyRevision"], "keep": keep, "take": take})
	request := Object{"id": input["id"], "projectId": project, "author": user, "type": "change", "decisionKind": memoryConflict,
		"resourceId": proposed["resourceId"], "title": proposed["title"], "status": "pending", "baseRevision": current["revision"],
		"policyRevision": policy["policyRevision"], "previewHash": preview, "createdAt": stamp()}
	inserted := q.One(`insert into orka.review_requests values($1,$2,$3,$4,$5,$6)
		on conflict(project_id,id) do update set payload=excluded.payload,content=excluded.content
		where orka.review_requests.author=excluded.author and orka.review_requests.request_hash=excluded.request_hash
		and orka.review_requests.payload->>'decisionKind'='memory_conflict' and orka.review_requests.payload->>'status' in ('pending','stale')
		returning id`, project, input["id"], user, memoryRequestHash(input), request, content)
	if !q.Require(inserted != nil, 409, "Retry ID reused with different content") {
		return nil
	}
	s.appendLog(q, project, Object{"action": "request.created", "actor": user, "subject": user, "requestId": input["id"], "requestType": "change"}, false, "created:"+text(input["id"]))
	return memoryPending(request)
}

func (s *Store) memoryDecisionText(q *Queries, project string, r Object) string {
	if flag(r["deleted"]) {
		return ""
	}
	file := object(array(r["files"])[0])
	return string(s.readBlob(q, project, text(file["hash"])))
}

// Refresh on inspection as well as uploader retries. A selected share or suggestion
// can have already left its sender's outbox when a new revision invalidates it.
func (s *Store) refreshMemoryDecision(q *Queries, project string, request, content, policy Object) (Object, Object) {
	current := s.resource(q, project, text(request["resourceId"]))
	if !includes([]string{"pending", "stale"}, text(request["status"])) || memoryDecisionCurrent(request, policy, current) {
		return request, content
	}
	author := text(request["author"])
	if q.One("select 1 from orka.members where project_id=$1 and user_id=$2", project, author) == nil {
		return request, content
	}
	mode := "publish"
	if flag(content["suggestion"]) {
		mode = "suggest"
	}
	if accessRanks[text(s.access(q, author, project, current)["mode"])] < accessRanks[mode] || !s.requestReadable(q, author, project, request, object(content["resource"])) {
		return request, content
	}
	reply := s.change(q, author, object(content["change"]), ChangeOptions{Preview: flag(content["suggestion"])})
	if !q.Require(reply["status"] == "approval_required", 409, "Memory decision unavailable") {
		return request, content
	}
	row := q.One("select payload,content from orka.review_requests where project_id=$1 and id=$2", project, request["id"])
	return object(row["payload"]), object(row["content"])
}

func (s *Store) applyMemoryDecision(q *Queries, project string, request, content, policy, v Object) {
	decision := text(v["decision"])
	choice := text(v["memoryChoice"])
	if !q.Require(decision == "approve" && choice == "accept_incoming" || decision == "reject" && choice == "keep_current", 409, "Choose which memory version to keep") {
		return
	}
	current := s.resource(q, project, text(request["resourceId"]))
	if !memoryDecisionCurrent(request, policy, current) {
		request["status"] = "stale"
		return
	}
	if !q.Require(s.requestReadable(q, text(request["author"]), project, request, object(content["resource"])), 403, "Proposer no longer has access to the source context") {
		return
	}
	input := object(content["change"])
	selected := object(content["resource"])
	request["status"] = "approved"
	if choice == "keep_current" {
		selected = object(content["keepResource"])
		request["status"] = "rejected"
	}
	if choice == "keep_current" && Hash(resourceInputOnly(current)) == Hash(selected) {
		// Keeping the exact accepted snapshot acknowledges the upload without
		// fabricating a revision. Recheck the proposer's current publication rights.
		mode := "publish"
		if flag(content["suggestion"]) {
			mode = "suggest"
		}
		s.requireAccess(q, text(request["author"]), project, current, mode, false)
		s.requireActiveSource(q, project, current["sourceId"])
		receipt := Object{"conflict": false, "event": Object{"revision": current["revision"], "resource": current, "activity": nil, "conflicts": []any{}}, "memoryDecision": Object{"requestId": request["id"], "status": request["status"]}}
		q.Exec("insert into orka.receipts values($1,$2,$3,$4,$5)", project, request["author"], request["id"], Hash(input), receipt)
		return
	}
	reviewed := merge(input, Object{"baseRevision": current["revision"], "resource": selected})
	reply := s.change(q, text(request["author"]), reviewed, ChangeOptions{Exact: true, Review: flag(content["suggestion"]), Original: input})
	if q.err == nil {
		reply["memoryDecision"] = Object{"requestId": request["id"], "status": request["status"]}
		q.Exec("update orka.receipts set payload=$4 where project_id=$1 and author=$2 and id=$3", project, request["author"], request["id"], reply)
	}
}
