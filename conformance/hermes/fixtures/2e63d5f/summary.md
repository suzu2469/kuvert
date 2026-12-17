# Hermes conformance run

- Hermes: `Hermes Agent vgit.2e63d5f (2026.9.24) · stable · local 2e63d5f96372
Install directory: <hermes>`
- Checkout: `2e63d5f9` 2e63d5f963722790b3531d1160a843eeac4901a0 2026-12-14 fix(gateway): narrow the current signature before reading its revision
- Gateway code_sha: `2e63d5f963722790b3531d1160a843eeac4901a0`

## A. Approval answered from kuvert (allow once) — PASS

- [x] 要検証3: the on_session_prompt webhook carries prompt_id, execution_generation and the command
- [x] 要検証4: reconcile (session.active_list → session.resume) lists the same approval
- [x] approval.respond once answers resolved
- [x] the turn ends completed
- [x] the approved command ran (target directory removed)
- [x] on_session_prompt_settled names the prompt
- [x] exactly one decision, choice once
- [x] keys typed into the stale dialog add no second decision
- [x] session.transcript (order latest) holds the final reply
- observed: choices offered: `["once", "deny", "session", "always"]`
- observed: terminal still shows the approval dialog after kuvert answered (classic CLI): `true`
- observed: text typed in the terminal after kuvert answered reaches the model: `false`
- observed: terminal shows the final reply once a key was pressed: `true`
- observed: post_llm_call carries the final reply: `"KUVERT_DONE {\"output\": \"\", \"exit_code\": 0, \"error\": null, \"approval\": \"Command required approval (delete in root path) and was approved by the user.\"}"`

## B. Deny, and the fences around approval.respond — PASS

- [x] a newer execution_generation is refused (stale_generation)
- [x] an older execution_generation is refused
- [x] an unknown prompt_id is refused
- [x] a choice outside the offered set is refused
- [x] nothing ran while the answers were refused
- [x] deny answers resolved
- [x] a second answer does not resolve again
- [x] the denied command did not run (target still there)
- [x] exactly one decision, choice deny
- observed: turn outcome after deny: `{"exit_reason": "text_response(finish_reason=stop)", "outcome": "completed", "session_id": "local-defe31bf1ccba79d6754aa6ba9d59c450e9ad773aab10f37d67ddd1856675b18", "signal": "turn_ended"}`

## C. Terminal and kuvert answer the same approval at once — PASS

- [x] exactly one decision was applied
- [x] kuvert's reply and the filesystem agree with the decision that won
- observed: winner: `{"decision": "deny", "kuvert_status": "resolved"}`
- observed: turn outcome: `{"exit_reason": "text_response(finish_reason=stop)", "outcome": "completed", "session_id": "local-5d7ebf5b37b5b2fdc03847826a942b9fd91ab62d0826be098665284ade9c51cf", "signal": "turn_ended"}`

## D. Clarify answered from kuvert — PASS

- [x] the clarify webhook carries request_id (srq-…), the question and its choices
- [x] 要検証4: reconcile lists the open clarify (from open_requests)
- [x] clarify.lock answers ok with nothing remaining
- [x] the turn ends completed
- [x] on_session_prompt_settled names the clarify
- [x] the model received kuvert's answer as the tool result
- [x] a second answer is not taken
- observed: choices as offered (Hermes marks the first one): `["staging (Recommended)", "production"]`
- observed: settled reason: `["resolved"]`
- observed: terminal shows the reply without any key press: `true`

## E. Completion, then the next instruction sent from kuvert — PASS

- [x] a finished turn arrives as on_session_end completed
- [x] post_llm_call carries the reply text
- [x] prompt.submit is idempotent by input_id (same admission_id)
- [x] the instruction reached the model once
- observed: terminal shows kuvert's instruction and its reply: `true`

## F. Turn interrupted in the terminal — PASS

- [x] on_session_end says interrupted
- observed: exit reason: `"interrupted_during_api_call"`

## G. Provider error during a turn — PASS

- [x] api_request_error arrives with the status code
- [x] no on_session_end follows the error (kuvert must not wait for one)
- [x] a joined connection sees message.complete for the failed turn
- observed: webhooks for the failed turn: `["api_request_error"]`
- observed: gateway events seen while joined: `["gateway.ready", "session.info", "message.start", "session.info", "agent.step", "agent.print", "agent.print", "status.update", "agent.print", "session.usage", "session.info", "message.complete", "session.info", "sessions.changed", "platforms.changed"]`
- observed: active_list status after the error: `"idle"`

## H. kuvert offline when the approval opens; found again by reconcile — PASS

- [x] Hermes gives up on on_session_prompt while kuvert's receiver is down (gateway log)
- [x] reconcile finds the approval the webhook never delivered
- [x] the dropped webhook is not delivered later
- [x] the kuvert-outbox plugin kept the prompt while kuvert was down
- [x] answering the reconciled approval resolves it
- [x] the turn's end arrives once kuvert is back
- [x] the approved command ran

## I. kuvert joined without client.capabilities while a clarify opens — PASS

- [x] a joined connection without client.capabilities does not take the clarify from the terminal
- observed: client.capabilities reply: `null`
- observed: kuvert's connection received the clarify as a server request: `true`
- observed: clarify settled without anyone answering: `[]`
- observed: clarify still open after kuvert's connection closed: `true`
- observed: how the clarify settled in the end: `[{"prompt_id": "srq-322ee505bf6b", "reason": "resolved", "session_id": "local-161010ee4232d57f0b4187710b9adeca60aec845a407102fff6525288622f325", "signal": "prompt_settled"}]`
- observed: tool result the model received: `"{\"responses\": [{\"question\": \"Which deploy target should I use?\", \"choices_offered\": [\"staging\", \"production\"], \"status\": \"answered\", \"user_response\": \"staging\"}], \"outcome\": \"submitted\"}"`

## J. kuvert joined with client.capabilities {server_requests:true}, never answering — PASS

- [x] a silent connection that declared server_requests does not take the clarify from the terminal
- observed: client.capabilities reply: `{"canonical_clarify_batch": true, "client_activity": true, "client_activity_connection": true, "declines_not_shown": true, "device_bridge": true, "device_bridge_connections": true, "device_bridge_profiles": true, "project_sessions_paging": true, "server_requests": ["approval", "clarify", "device.aut`
- observed: kuvert's connection received the clarify as a server request: `true`
- observed: clarify settled without anyone answering: `[]`
- observed: clarify still open after kuvert's connection closed: `true`
- observed: how the clarify settled in the end: `[{"prompt_id": "srq-0c8670ef9c3e", "reason": "resolved", "session_id": "local-98510d137cd24b75f23018e340530adf153bc1319d962bc3f8ed66e14677bba4", "signal": "prompt_settled"}]`
- observed: tool result the model received: `"{\"responses\": [{\"question\": \"Which deploy target should I use?\", \"choices_offered\": [\"staging\", \"production\"], \"status\": \"answered\", \"user_response\": \"staging\"}], \"outcome\": \"submitted\"}"`

## K. kuvert declares server_requests and answers the clarify with -32601 — PASS

- observed: client.capabilities reply: `{"canonical_clarify_batch": true, "client_activity": true, "client_activity_connection": true, "declines_not_shown": true, "device_bridge": true, "device_bridge_connections": true, "device_bridge_profiles": true, "project_sessions_paging": true, "server_requests": ["approval", "clarify", "device.aut`
- observed: kuvert's connection received the clarify as a server request: `true`
- observed: clarify settled without anyone answering: `[]`
- observed: clarify still open after kuvert's connection closed: `true`
- observed: how the clarify settled in the end: `[{"prompt_id": "srq-7fc74f2f4267", "reason": "resolved", "session_id": "local-3dc6f7fbeb8150da30bb6b498a7a80971cb8c5eae6b02f8639e6c5ae51dfdaa3", "signal": "prompt_settled"}]`
- observed: tool result the model received: `"{\"responses\": [{\"question\": \"Which deploy target should I use?\", \"choices_offered\": [\"staging\", \"production\"], \"status\": \"answered\", \"user_response\": \"staging\"}], \"outcome\": \"submitted\"}"`
- observed: verdict: `"an error reply from kuvert leaves the terminal's clarify open"`

## M. Detection from the gateway alone (no webhooks) — PASS

- [x] session.active_list shows the session as waiting during an approval
- [x] answering with the offered label 'staging (Recommended)' reaches the model as the bare choice
- observed: session.active_list status during a clarify: `["waiting", "waiting"]`
- observed: events an unjoined connection received: `["gateway.ready", "platforms.changed", "sessions.changed"]`
- observed: sessions.changed payloads name the session or its status: `true`
- observed: server requests an unjoined connection received: `[]`

## L. Gateway stopped and started while an approval waits — PASS

- [x] attach --start brings a gateway back
- [x] an answer either resolves the live prompt or runs nothing
- observed: hermes gateway stop while an approval waits: `{"code": 1, "stdout": "✗ Refusing to stop the gateway: 1 live session(s) would be interrupted.\n  • chat turn agent:main:local:dm:local-32be4087e4438afeaed136c8865df6bb295edab356f676c1dde3daef3dc53bd3 pid 18467, running 0s ["}`
- observed: hermes gateway stop --yes: `{"code": 0, "stdout": "⚠ --yes: stop proceeds: 1 live session(s) would be interrupted.\n  • chat turn agent:main:local:dm:local-32be4087e4438afeaed136c8865df6bb295edab356f676c1dde3daef3dc53bd3 pid 18467, running 1s [model ku"}`
- observed: webhooks after the stop: `["post_approval_response", "on_human_input_resolved", "on_session_end", "on_session_prompt_settled", "on_session_finalize"]`
- observed: new gateway instance: `true`
- observed: the approval after the restart: `[]`
- observed: answering with the pre-restart prompt_id/generation: `"stale_generation"`
- observed: target directory after the restart and the answer: `"kept"`
- observed: webhooks for the session from the stop on: `[["post_approval_response", null], ["on_human_input_resolved", null], ["on_session_end", "interrupted"], ["on_session_prompt_settled", "settled"], ["on_session_finalize", null], ["on_session_open", null], ["on_session_open", null], ["on_session_open", null]]`

## O. Idle exit of a gateway started by attach --start — PASS

- [x] a held connection keeps the gateway alive past its idle limit
- observed: seconds until an unattended gateway exited (idle setting 15): `37`
- observed: seconds until it exited after kuvert let go: `23`

## P. Cost of connecting per answer — PASS

- observed: hermes gateway attach --json, whole process: `{"median_ms": 1258, "max_ms": 1417}`
- observed: attach + connect + one call (runtime.describe), whole probe: `{"median_ms": 1070, "max_ms": 1187}`
- observed: request round trip on an open connection (all recorded frames): `{"median_ms": 4, "max_ms": 222}`

## Q. kuvert's frames against tui_gateway/contracts — PASS

- [x] approval.respond: 11/11 frames valid (canonical)
- [x] clarify.lock: 3/3 frames valid (canonical)
- [x] client.capabilities: 2/2 frames valid (methods)
- [x] prompt.submit: 2/2 frames valid (canonical)
- [x] runtime.describe: 5/5 frames valid (canonical)
- [x] session.active_list: 11/11 frames valid (methods)
- [x] session.detach: 76/76 frames valid (canonical)
- [x] session.resume: 76/76 frames valid (canonical)
- [x] session.transcript: 1/1 frames valid (canonical)
- observed: (reply to a server request): `1`
