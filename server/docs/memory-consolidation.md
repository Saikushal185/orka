# Memory consolidation with JEV

## Learned-memory sync

Orka compares the uploader’s base snapshot, the accepted memory and the incoming text under the project transaction lock. It applies independent additions and uncontested deletions locally in the planner, and deduplicates identical edits. Replacements, overlapping changes and different concurrent insertions at the same position go to JEV. The provider receives the base, current and incoming text of each disputed span in a batch. Contradictions in unrelated files or independent additions at different positions fall outside this comparison.

The server uses JEV 1.13.0 with four choices. It can keep the exact accepted text, use the exact incoming text, keep both, or ask the project owner. An explicit ask, a winning probability below 0.65 or a lead below 0.15 opens an owner decision. A qualifying score of at least 0.85 can publish directly. For intermediate scores, one additional batch presents only those spans with current and incoming exchanged. Both judgments must select the same text, or both must choose to keep both texts. Disagreement opens an owner decision. A verification outage leaves the upload pending for retry. Both batches share a five-second deadline. The revision event records each automatic decision, and keeping both preserves the original current-then-incoming order. Both owner alternatives retain the other successful edits in the memory.

### Owner decisions

A semantic deferral persists one immutable preview in the project’s Reviews inbox before an accepted memory revision advances. Both self-hosted and managed projects support this flow. The uploader and current project owner can inspect the two complete versions while authorized. Only the current project owner can choose. Ordinary suggestions and governed instruction files continue through their existing permission and revision controls.

The request has `type: "change"` and `decisionKind: "memory_conflict"`. Its detail contains `content.memoryDecision.currentText` and `proposedText`. The governance `decide` action requires the exact `previewHash`, current `expectedPolicyRevision`, and either `approve` with `memoryChoice: "accept_incoming"` or `reject` with `memoryChoice: "keep_current"`. Each choice applies to the disputed spans. Both complete alternatives preserve independent edits and their source references. If keeping the accepted result changes no bytes or metadata, the server records the decision without advancing the resource revision.

A changed accepted resource or policy invalidates the preview. The next upload retry or owner inspection can regenerate the alternatives under the same request ID subject to the proposer’s current permissions. A lost acknowledgment replays the original receipt. Terminal receipts include `memoryDecision.requestId` and `memoryDecision.status`. Selected sharing initially returns its existing `approval_required` result. Clients can read `memoryDecisionPush: 1` in project capabilities and use `POST /v2/sync/push?memoryDecision=1`. After the review commits, HTTP 202 returns `{status: "approval_required", request}`. After the owner decides, replaying the frozen request ID returns the terminal receipt. Direct sync without this opt-in returns HTTP 503 with code `owner_decision_pending` and the legacy message `Memory consolidation pending: jev_uncertain` so older uploaders keep their pending edit and drain other work.

### Provider configuration and failures

The shared server settings are `MEMORY_JEV_ENABLED` (default `true`) and `JEV_API_KEY` (`TYPESAFE_API_KEY` is the compatibility alias). Set the key only on the server. For learned memories, more than 128 disputed spans or over 24,000 serialized span bytes sends the edit directly to the owner for review. Both choices include the uncontested edits. Disabled or unavailable inference and invalid responses on inputs within the limits defer the upload for retry. The provider gets a five-second total deadline with at most one retry for a transient failure. Whole-resource deletions use the existing version and permission checks.

## Verification

The PostgreSQL memory integration suite exercises durable owner reviews, both choices, permission and revision checks, negotiated responses, and replay of the original receipt. The resolver unit tests exercise the size limits, provider failures and marginal decisions.
