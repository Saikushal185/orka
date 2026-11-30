package server

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"testing"
	"time"
)

func TestOwnerDecisionPreservesMixedEdits(t *testing.T) {
	resolver := memoryResolverFunc(func(_ context.Context, state Object) ([]Object, error) {
		if got := len(array(state["conflicts"])); got != 2 {
			t.Fatalf("got %d disputed spans", got)
		}
		return []Object{{"choice": "ask"}, {"choice": "keep_both"}}, nil
	})
	_, _, err := ConsolidateLearnedMemory(t.Context(), "Quota\nApproved\nEnd\n", "Quota\nSigned 10\nApproved\nKeep blue\nEnd\n", "Quota\nSigned 20\nApproved\nKeep green\nEnd\nNew note\n", Object{}, resolver)
	d, ok := err.(*MemoryOwnerDecision)
	if !ok || d.CurrentText != "Quota\nSigned 10\nApproved\nKeep blue\nKeep green\nEnd\nNew note\n" || d.ProposedText != "Quota\nSigned 20\nApproved\nKeep blue\nKeep green\nEnd\nNew note\n" {
		t.Fatalf("unexpected alternatives %#v", err)
	}
}

func TestOversizedLearnedMemoryPreservesOwnerAlternatives(t *testing.T) {
	base := strings.Repeat("old", 5000) + "\nunchanged\n"
	newLine := strings.Repeat("new", 5000) + "\n"
	resolver := &JevResolver{Enabled: true, APIKey: "fixture", Client: &http.Client{Transport: jevTransportFunc(func(*http.Request) (*http.Response, error) {
		t.Fatal("oversized disputed spans were sent to the provider")
		return nil, nil
	})}}
	_, _, err := ConsolidateLearnedMemory(t.Context(), base, base, newLine+"unchanged\nlocal addition\n", Object{}, resolver.OwnerDecisions())
	decision, ok := err.(*MemoryOwnerDecision)
	if !ok || decision.CurrentText != base+"local addition\n" || decision.ProposedText != newLine+"unchanged\nlocal addition\n" {
		t.Fatalf("wanted complete owner alternatives including the uncontested addition, got %T", err)
	}
}

func TestLearnedMemoryDecisionLimits(t *testing.T) {
	hunk := Object{"base": "", "current": "", "incoming": ""}
	for _, tc := range []struct {
		name         string
		count, bytes int
		oversized    bool
	}{
		{"128 spans", 128, 0, false}, {"129 spans", 129, 0, true},
		{"24000 bytes", 1, 24000, false}, {"24001 bytes", 1, 24001, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			hunks := make([]any, tc.count)
			for i := range hunks {
				hunks[i] = clone(hunk)
			}
			if tc.bytes > 0 {
				object(hunks[0])["current"] = strings.Repeat("x", tc.bytes-len(jsonBytes(hunks)))
			}
			calls := 0
			client := &JevResolver{Enabled: true, APIKey: "fixture", Client: &http.Client{Transport: jevTransportFunc(func(*http.Request) (*http.Response, error) {
				calls++
				return nil, errors.New("fixture provider offline")
			})}}
			answers, err := client.OwnerDecisions().Resolve(t.Context(), Object{"conflicts": hunks})
			if !tc.oversized {
				if err == nil || err.Error() != "Memory consolidation pending: jev_network" || calls != 2 || len(answers) != 0 {
					t.Fatalf("eligible input: answers=%d calls=%d error=%v", len(answers), calls, err)
				}
				return
			}
			if err != nil || calls != 0 || len(answers) != tc.count {
				t.Fatal("oversized input must go directly to the owner")
			}
			for _, answer := range answers {
				if answer["choice"] != "ask" {
					t.Fatal("disputed span was resolved without an owner")
				}
			}
		})
	}
}

// The fixture calls the actual v2 routes, including missing acknowledgments, on a
// disposable database. Both project modes share the same API implementation.
func TestMemoryOwnerDecisionPostgres(t *testing.T) {
	url := os.Getenv("ORKA_TEST_MEMORY_DECISION_DATABASE_URL")
	if url == "" {
		t.Skip("requires disposable API integration database")
	}
	store, err := Open(t.Context(), url, t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer store.Pool.Close()
	if err := store.Migrate(t.Context(), false); err != nil {
		t.Fatal(err)
	}
	for _, tc := range []struct {
		name               string
		governed, selected bool
		choice             string
	}{
		{"ungoverned push keep", false, false, "keep_current"}, {"governed selected take", true, true, "accept_incoming"}, {"governed selected keep", true, true, "keep_current"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			owner, writer, other, device, resource := newID(), newID(), newID(), newID(), newID()
			var project string
			run := func(fn func(*Queries) any) any {
				t.Helper()
				result, err := store.transaction(t.Context(), fn)
				if err != nil {
					t.Fatal(err)
				}
				return result
			}
			run(func(q *Queries) any {
				project = store.createProject(q, owner, "Decision fixture", tc.governed, nil, nil, false)
				q.Exec("insert into orka.members values($1,$2,'member'),($1,$3,'member')", project, writer, other)
				store.device(q, writer, device, "Fixture", nil)
				return nil
			})
			api := NewAPI(store, AuthSettings{Mode: "self-hosted", Password: true}, "")
			api.Authenticate = func(_ context.Context, token string) (string, error) { return token, nil }
			call := func(user, path string, body Object, want int) any {
				t.Helper()
				rec := httptest.NewRecorder()
				req := httptest.NewRequest(http.MethodPost, path, bytes.NewReader(jsonBytes(body)))
				req.Header.Set("Authorization", "Bearer "+user)
				req.Header.Set("X-Orka-Governance", "1")
				api.ServeHTTP(rec, req)
				if rec.Code != want {
					t.Fatalf("%s %s: status %d, wanted %d: %s", path, text(body["action"]), rec.Code, want, rec.Body)
				}
				value, err := decode(rec.Body.Bytes())
				if err != nil {
					t.Fatal(err)
				}
				return value
			}
			change := func(revision int64, body string) Object {
				t.Helper()
				file := run(func(q *Queries) any {
					h := store.putBlob(q, project, []byte(body))
					q.Exec("insert into orka.blobs(project_id,hash,size) values($1,$2,$3) on conflict do nothing", project, h, len(body))
					q.Exec("insert into orka.blob_uploads values($1,$2,$3) on conflict do nothing", project, h, writer)
					return Object{"path": "content.md", "hash": h, "size": len(body), "executable": false}
				})
				return Object{"version": 2, "projectId": project, "id": newID(), "deviceId": device, "baseRevision": revision, "resource": Object{"resourceId": resource, "kind": "memory", "source": "codex", "logicalPath": "codex/memory.md", "title": "Build notes", "deleted": false, "files": []any{file}}}
			}
			action := func(user, name string, input Object, code int) any {
				t.Helper()
				return call(user, "/v2/governance/action", Object{"action": name, "input": merge(input, Object{"projectId": project})}, code)
			}
			const push = "/v2/sync/push"
			refID := newID()
			ref := change(0, "Upstream notes\n")
			ref["resource"] = merge(object(ref["resource"]), Object{"resourceId": refID, "logicalPath": "codex/upstream.md"})
			call(writer, push, ref, 200)
			first := call(writer, push, change(0, "Quota 10\nChecks\n"), 200)
			base := number(field(field(first, "event"), "revision"))
			incoming := change(base, "Quota 20\nChecks\nRun audit\n")
			object(incoming["resource"])["contextSources"] = []any{refID}
			calls := 0
			unavailable := true
			store.Resolver = memoryResolverFunc(func(_ context.Context, state Object) ([]Object, error) {
				calls++
				if unavailable {
					return nil, memoryUnavailable("jev_network")
				}
				answers := []Object{}
				for range array(state["conflicts"]) {
					answers = append(answers, Object{"choice": "ask"})
				}
				return answers, nil
			})
			target, status := push, 503
			if tc.selected {
				target, status = "/v2/sharing/selected?memoryDecision=1", 200
			}
			call(writer, target, incoming, 503)
			if len(array(action(owner, "requests", Object{}, 200))) != 0 {
				t.Fatal("provider failure opened a decision")
			}
			unavailable = false
			pending := call(writer, target, incoming, status)
			if tc.selected && field(pending, "status") != "approval_required" {
				t.Fatal("selected sharing published pending memory")
			}
			negotiated := call(writer, push+"?memoryDecision=1", incoming, http.StatusAccepted)
			request := object(field(negotiated, "request"))
			if field(negotiated, "status") != "approval_required" || request["id"] != incoming["id"] || request["projectId"] != project || request["resourceId"] != resource || request["status"] != "pending" {
				t.Fatal("opted-in uploader did not receive the original durable pending request")
			}
			legacyPending := call(writer, push, incoming, http.StatusServiceUnavailable)
			if field(legacyPending, "code") != "owner_decision_pending" {
				t.Fatal("legacy uploader lost its compatible pending response")
			}
			call(writer, target, incoming, status)
			if calls != 2 {
				t.Fatalf("dropped response repeated inference: %d", calls)
			}
			wrongBody := merge(incoming, Object{"baseRevision": 0})
			call(writer, target, wrongBody, 409)
			requests := array(action(owner, "requests", Object{}, 200))
			if len(requests) != 1 {
				t.Fatalf("wanted one request: %v", requests)
			}
			if len(array(action(other, "requests", Object{}, 200))) != 0 {
				t.Fatal("unrelated publisher saw review")
			}
			request = object(requests[0])
			id := Object{"id": request["id"]}
			action(other, "request", id, 403)
			detail := action(owner, "request", id, 200)
			preview := object(field(field(detail, "content"), "memoryDecision"))
			if preview["currentText"] != "Quota 10\nChecks\nRun audit\n" || preview["proposedText"] != "Quota 20\nChecks\nRun audit\n" {
				t.Fatalf("partial preview: %v", preview)
			}
			makeDecision := func(r Object) Object {
				decision := "approve"
				if tc.choice == "keep_current" {
					decision = "reject"
				}
				return merge(id, Object{"previewHash": r["previewHash"], "expectedPolicyRevision": r["policyRevision"], "decision": decision, "memoryChoice": tc.choice})
			}
			decide := makeDecision(request)
			action(writer, "decide", decide, 403)
			noChoice := clone(decide)
			delete(noChoice, "memoryChoice")
			action(owner, "decide", noChoice, 409)
			// An independent write is allowed while review is pending. Stale choices
			// cannot revert that write. Replaying the original creates a fresh preview.
			newHead := call(writer, push, change(base, "New header\nQuota 10\nChecks\n"), 200)
			if number(field(field(newHead, "event"), "revision")) != base+1 {
				t.Fatal("pending decision advanced resource revision")
			}
			old := action(owner, "decide", decide, 200)
			if field(old, "status") != "stale" {
				t.Fatal("old decision overwrote newer version")
			}
			if tc.selected {
				reopened := action(owner, "request", id, 200)
				if field(field(reopened, "request"), "status") != "pending" {
					t.Fatal("owner could not reopen stale selected share")
				}
			} else {
				call(writer, target, incoming, status)
			}
			requests = array(action(owner, "requests", Object{}, 200))
			if len(requests) != 1 || field(requests[0], "id") != request["id"] {
				t.Fatal("refresh duplicated decision")
			}
			fresh := object(requests[0])
			if fresh["previewHash"] == request["previewHash"] {
				t.Fatal("stale hash reused")
			}
			action(owner, "decide", decide, 409)
			// A policy bump also fences the preview. The author still has authority.
			if tc.governed {
				migration := object(action(owner, "migration-preview", Object{}, 200))
				rules := defaultRolePolicies()
				object(rules["member"])["memory"] = "write"
				action(owner, "save-role-policy", Object{"expectedPolicyRevision": fresh["policyRevision"], "operationId": newID(), "policies": rules, "migrationHash": migration["migrationHash"]}, 200)
				if old := object(array(action(owner, "requests", Object{}, 200))[0]); old["status"] != "stale" || old["policyRevision"] != fresh["policyRevision"] {
					t.Fatal("role migration grandfathered a memory decision")
				}
			} else {
				run(func(q *Queries) any {
					q.Exec("update orka.projects set policy_revision=policy_revision+1 where id=$1", project)
					return nil
				})
			}
			action(owner, "decide", makeDecision(fresh), 409)
			call(writer, target, incoming, status)
			fresh = object(array(action(owner, "requests", Object{}, 200))[0])
			decide = makeDecision(fresh)
			if tc.governed {
				run(func(q *Queries) any {
					store.setRule(q, project, refID, writer, Object{"mode": "hidden", "canShare": false})
					return nil
				})
				action(owner, "decide", merge(decide, Object{"decision": "reject", "memoryChoice": "keep_current"}), 403)
				run(func(q *Queries) any {
					q.Exec("delete from orka.resource_access where project_id=$1 and resource_id=$2 and user_id=$3", project, refID, writer)
					return nil
				})
			}
			settled := action(owner, "decide", decide, 200)
			if field(settled, "status") == "pending" || field(settled, "status") == "stale" {
				t.Fatal("owner failed to settle")
			}
			if Canonical(action(owner, "decide", decide, 200)) != Canonical(settled) {
				t.Fatal("decision retry changed result")
			}
			statuses := map[string]int{}
			for _, log := range array(field(action(owner, "logs", Object{}, 200), "items")) {
				if field(log, "requestId") == request["id"] && field(log, "status") != nil {
					statuses[text(field(log, "status"))]++
				}
			}
			if len(statuses) != 2 || statuses[text(field(settled, "status"))] != 1 || statuses["stale"] != 1 {
				t.Fatalf("wanted one final and one stale audit entry, got %v", statuses)
			}
			before := calls
			receipt := call(writer, push, incoming, 200)
			if field(field(receipt, "memoryDecision"), "status") != field(settled, "status") {
				t.Fatal("terminal receipt missing decision")
			}
			if tc.selected {
				wantStatus := "published"
				if tc.choice == "keep_current" {
					wantStatus = "rejected"
					legacy := call(writer, "/v2/sharing/selected", incoming, 200)
					summary := object(field(legacy, "request"))
					if field(legacy, "status") != "approval_required" || summary["status"] != "rejected" || summary["id"] != incoming["id"] || summary["resourceId"] != resource || summary["projectId"] != project {
						t.Fatal("older desktop cannot acknowledge a rejected selected share")
					}
				}
				replayed := call(writer, target, incoming, 200)
				if field(replayed, "status") != wantStatus || Canonical(field(replayed, "receipt")) != Canonical(receipt) {
					t.Fatal("selected share lost the owner's terminal disposition on retry")
				}
			}
			r := object(field(field(receipt, "event"), "resource"))
			expect := "New header\nQuota 10\nChecks\nRun audit\n"
			if tc.choice == "accept_incoming" {
				expect = "New header\nQuota 20\nChecks\nRun audit\n"
			}
			got := run(func(q *Queries) any { return store.memoryDecisionText(q, project, r) })
			if !includes(stringsOf(r["contextSources"]), refID) {
				t.Fatal("retained text lost source provenance")
			}
			if got != expect {
				t.Fatalf("wrong committed text: %q", got)
			}
			if Canonical(receipt) != Canonical(call(writer, push, incoming, 200)) || calls != before {
				t.Fatal("lost ACK reapplied owner decision")
			}
			if !tc.selected {
				// An actual oversized replacement takes the same durable HTTP path without inference.
				store.Resolver = &JevResolver{}
				frozen := change(number(r["revision"]), strings.Replace(expect, "Quota 10", strings.Repeat("large", 5000), 1))
				path := push + "?memoryDecision=1"
				start := call(writer, path, frozen, http.StatusAccepted)
				waiting := object(field(start, "request"))
				if waiting["id"] != frozen["id"] || waiting["baseRevision"] != r["revision"] || Canonical(call(writer, path, frozen, http.StatusAccepted)) != Canonical(start) {
					t.Fatal("oversized replacement was published or duplicated on retry")
				}
				action(owner, "decide", Object{"id": waiting["id"], "decision": "reject", "memoryChoice": "keep_current", "previewHash": waiting["previewHash"], "expectedPolicyRevision": waiting["policyRevision"]}, 200)
				final := call(writer, path, frozen, 200)
				if field(field(final, "memoryDecision"), "status") != "rejected" || field(field(final, "event"), "revision") != r["revision"] {
					t.Fatal("rejected oversized replacement changed the accepted revision")
				}
			}
			if tc.selected {
				// A concurrent accepted edit can settle the disputed span while the
				// original upload still has a distinct, deterministic line addition.
				base = number(r["revision"])
				next := change(base, "New header\nQuota 30\nChecks\nRun audit\nRetain note\n")
				call(writer, target, next, status)
				store.Resolver = memoryResolverFunc(func(_ context.Context, state Object) ([]Object, error) {
					result := []Object{}
					for range array(state["conflicts"]) {
						result = append(result, memoryAnswer("accept_incoming"))
					}
					return result, nil
				})
				call(writer, push, change(base, "New header\nQuota 30\nChecks\nRun audit\n"), 200)
				detail := action(owner, "request", Object{"id": next["id"]}, 200)
				alternatives := object(field(field(detail, "content"), "memoryDecision"))
				if alternatives["currentText"] != alternatives["proposedText"] || alternatives["currentText"] != "New header\nQuota 30\nChecks\nRun audit\nRetain note\n" {
					t.Fatalf("regenerated alternative dropped agreed edits: %v", alternatives)
				}
			}
		})
	}
}

func TestOwnerVerifiesOnlyMarginalChoicesInSwappedOrder(t *testing.T) {
	cases := []struct {
		first, verify, want   string
		firstVote, secondVote float64
	}{
		{"keep_current", "accept_incoming", "keep_current", .65, .75},
		{"accept_incoming", "keep_current", "accept_incoming", .84, .65},
		{"keep_both", "keep_both", "keep_both", .8, .8},
		{"keep_current", "keep_current", "ask", .8, .8},
		{"accept_incoming", "accept_incoming", "ask", .8, .8},
		{"keep_current", "accept_incoming", "ask", .8, .6},
		{"keep_current", "", "ask", .64, 0},
		{"accept_incoming", "", "accept_incoming", .85, 0},
		{"ask", "", "ask", .9, 0},
	}
	vote := func(choice string, probability float64) Object {
		p := Object{"keep_current": 0., "accept_incoming": 0., "keep_both": 0., "ask": 0.}
		other := "ask"
		if choice == "ask" {
			other = "keep_current"
		}
		p[choice], p[other] = probability, 1-probability
		return Object{"type": "choice", "choice": choice, "confidence": probability, "probabilities": p}
	}
	hunks, swapped := []any{}, []any{}
	first, second := Object{}, Object{}
	for i, tc := range cases {
		base, current, incoming := fmt.Sprintf("base %d", i), fmt.Sprintf("current %d", i), fmt.Sprintf("incoming %d", i)
		hunks = append(hunks, Object{"base": base, "current": current, "incoming": incoming})
		first[fmt.Sprintf("conflict_%d", i)] = vote(tc.first, tc.firstVote)
		if tc.verify != "" {
			second[fmt.Sprintf("conflict_%d", len(swapped))] = vote(tc.verify, tc.secondVote)
			swapped = append(swapped, Object{"base": base, "current": incoming, "incoming": current})
		}
	}
	for _, outage := range []bool{false, true} {
		calls := 0
		var deadline time.Time
		r := &JevResolver{Enabled: true, APIKey: "test", Client: &http.Client{Transport: jevTransportFunc(func(req *http.Request) (*http.Response, error) {
			calls++
			when, ok := req.Context().Deadline()
			if !ok || (calls == 2 && when != deadline) {
				t.Fatal("provider calls must share a deadline")
			}
			deadline = when
			expected, answers := hunks, first
			if calls == 2 {
				if outage {
					return nil, errors.New("verification unavailable")
				}
				expected, answers = swapped, second
			}
			data, _ := io.ReadAll(req.Body)
			body, _ := decode(data)
			if calls > 2 || Canonical(field(field(body, "state"), "conflicts")) != Canonical(expected) {
				t.Fatal("wrong hunks or presentation order")
			}
			response := Object{"model": jevModel, "usage": Object{"input_tokens": 1, "output_tokens": 1}, "answers": answers}
			return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(string(jsonBytes(response))))}, nil
		})}}
		answers, err := r.OwnerDecisions().Resolve(t.Context(), Object{"conflicts": hunks})
		if calls != 2 || (err != nil) != outage || (outage && (answers != nil || !strings.Contains(err.Error(), "jev_network"))) {
			t.Fatalf("unexpected verification result: calls=%d answers=%v err=%v", calls, answers, err)
		}
		if !outage {
			for i, tc := range cases {
				if answers[i]["choice"] != tc.want || answers[i]["rawChoice"] != tc.first {
					t.Errorf("hunk %d: got %v, wanted %s", i, answers[i], tc.want)
				}
			}
		}
	}
}
