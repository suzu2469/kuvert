"""Check the kuvert decision-queue specs: typecheck, test, run, then break each invariant once.

Usage (from any folder):  python scripts/check-specs.py
Needs Node.js (npx). The last line is ALL CHECKS PASSED or SOME CHECKS FAILED (exit code 1).
Each mutation edits a copy of docs/workflows in a temp folder, so the specs are never changed.
A mutation is one (old, new) replacement, or a tuple of them applied together.
The script also fails when a `run ...Test` scenario is not reported as passing (a vacuous or skipped
scenario) or when an `observation` is reached by zero traces (the random runs never took that path).
"""
import os
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SPECS = os.path.join(ROOT, "docs", "workflows")
QUINT = ["npx", "-y", "@informalsystems/quint@0.35.0"]
RUN_ARGS = ["--max-steps=30", "--max-samples=20000"]
# decision-queue.qnt: the Slack round added a branch that takes 3 of every 10 steps, so the agreed
# rounds' paths get the same number of steps as before only with 45 steps per trace; 50000 samples keep
# the rarest observations (a snooze that wakes, a Slack send checked and resent) well above zero.
RUN_ARGS_BY_SPEC = {"decision-queue.qnt": ["--max-steps=45", "--max-samples=50000"]}
# A broken invariant stops the run at its first violation, so a larger budget only costs time on the
# rarest paths (a blank draft sent by hand is reached in about 0.2% of traces).
MUTATION_ARGS = ["--max-steps=30", "--max-samples=100000"]
# The Slack duplicate-post mutations need about 10000-20000 traces before their first violation (a crash
# or a lost response after the post, then a resend), so decision-queue.qnt gets 200000 samples.
MUTATION_ARGS_BY_SPEC = {"decision-queue.qnt": ["--max-steps=45", "--max-samples=200000"]}
SHELL = os.name == "nt"  # npx is a .cmd on Windows

FILES = [
    "queue.qnt", "choose-action.qnt", "snooze-item.qnt", "answer-confirmation.qnt",
    "undo-pending-action.qnt", "finalize-pending-action.qnt", "wake-snoozed-items.qnt",
    "reconnect-source.qnt", "ingest-linear.qnt", "ingest-hermes.qnt", "propose-action.qnt",
    "remake-proposal.qnt", "accept-proposal.qnt", "skip-item.qnt", "apply-to-source.qnt",
    "ingest-slack.qnt", "decision-queue.qnt", "summarize-inflow.qnt",
]


def quint(args, cwd):
    out = subprocess.run(QUINT + args, cwd=cwd, capture_output=True, text=True, encoding="utf-8", shell=SHELL)
    text = "\n".join(line for line in (out.stdout + out.stderr).splitlines() if "npm notice" not in line)
    return out.returncode, text


def section(title):
    print("\n" + "=" * 70 + "\n" + title + "\n" + "=" * 70, flush=True)


# (invariant to break, spec, file, old, new, what the mutation does)
MUTATIONS = [
    # --- 合意済みの性質（今の 19 個のうち、置き換えた auditNeverClaimsReflected を除く 18 個） ---
    ("confirmationRequiredGoesThroughDialog", "decision-queue.qnt", "choose-action.qnt",
     "if (needsConfirm(db.settings, target, kind))",
     "if (needsConfirm(db.settings, target, kind) and kind != MarkDone)",
     "完了だけ、片付けの確認を入れていても確認を飛ばす"),
    ("destructiveAllowAlwaysConfirmed", "decision-queue.qnt", "queue.qnt",
     "| Allow => if (target.destructive) AlwaysConfirm else BySetting(AgentCategory)",
     "| Allow => BySetting(AgentCategory)",
     "破壊的な許可も設定に従わせる"),
    ("reachingOthersAlwaysConfirmed", "decision-queue.qnt", "queue.qnt",
     "| React => AlwaysConfirm",
     "| React => BySetting(HousekeepingCategory)",
     "リアクションを片付けの設定に従わせる"),
    ("atMostOnePending", "decision-queue.qnt", "queue.qnt",
     "val previous = finalizeCurrent(db)",
     "val previous = { db: db, events: [] }",
     "次の操作で前の猶予中の操作を確定しない"),
    ("everyItemInExactlyOnePlace", "decision-queue.qnt", "undo-pending-action.qnt",
     "queue: if (resolved) db.queue else insertAt(db.queue, p.index, p.item),",
     "queue: db.queue,",
     "取り消しても項目をキューに戻さない"),
    ("undoneNeverFinalizedAndFinalizedNeverUndone", "decision-queue.qnt", "undo-pending-action.qnt",
     "pending: NothingPending,\n              log: setEntryState(db.log, p.entryId, EntryUndone),",
     "pending: db.pending,\n              log: setEntryState(db.log, p.entryId, EntryUndone),",
     "取り消しても猶予中の枠を空けない（取り消した操作が後で確定する）"),
    ("undoneNeverFinalizedAndFinalizedNeverUndone", "decision-queue.qnt", "undo-pending-action.qnt",
     "log: setEntryState(db.log, p.entryId, EntryUndone),",
     "log: setEntryState(db.log, p.entryId - 1, EntryUndone),",
     "取り消しが1つ前の（確定した）記録を取り消しにする"),
    ("undoOnlyWithinGrace", "decision-queue.qnt", "undo-pending-action.qnt",
     "if (now < p.endsAt) Ok(p) else Err(GraceExpired)",
     "Ok(p)",
     "猶予の終わりを過ぎても取り消せる"),
    ("answersOnlyWhenAllChoicesAnswered", "decision-queue.qnt", "choose-action.qnt",
     "if (unansweredCount(target) > 0)",
     "if (unansweredCount(target) > 1)",
     "未回答が1つなら回答できる"),
    ("repliesAreNeverBlank", "decision-queue.qnt", "choose-action.qnt",
     "if (isBlank(text)) Err(BlankReply)",
     "if (text == \"\") Err(BlankReply)",
     "空白だけの下書きを送れる"),
    ("confirmedContentIsWhatWasShown", "decision-queue.qnt", "answer-confirmation.qnt",
     "Act({ kind: preview.kind, content: preview.content }),",
     "Act({ kind: preview.kind, content: match current.draft { | DraftText(t) => if (preview.kind == SendReply) ReplyBody(t) else preview.content | NoDraft => preview.content } }),",
     "確定するときに今の下書きから本文を作り直す"),
    ("failureSavesNothing", "decision-queue.qnt", "decision-queue.qnt",
     "| Err(_) => db\n    }\n    val newEvents",
     "| Err(_) => { ...db, awaiting: NoDialog }\n    }\n    val newEvents",
     "失敗したら確認待ちを閉じる"),
    ("oneEventPerFinalizedEntry", "decision-queue.qnt", "undo-pending-action.qnt",
     "log: setEntryState(db.log, p.entryId, EntryUndone),\n            },\n            events: [],",
     "log: setEntryState(db.log, p.entryId, EntryUndone),\n            },\n            events: [ActionFinalized({ entryId: p.entryId, itemId: p.item.id, source: p.item.source, operation: p.operation })],",
     "取り消しでも「操作が確定した」を出す"),
    ("actionsComeFromItemKind", "decision-queue.qnt", "choose-action.qnt",
     "if (actionsFor(target.kind).contains(kind)) Ok(kind) else Err(ActionNotOffered)",
     "Ok(kind)",
     "項目の種類の表にない操作も選べる"),
    ("shareIsPercentOfTotal", "summarize-inflow.qnt", "summarize-inflow.qnt",
     "if (total == 0) NoShare else Percent(percentRounded(part, total))",
     "if (total == 0) NoShare else Percent(percentRounded(part, total + 1))",
     "割合の分母を1つずらす"),
    ("medianIsWithinRange", "summarize-inflow.qnt", "summarize-inflow.qnt",
     "else (sorted[half - 1] + sorted[half] + 1) / 2",
     "else (sorted[half - 1] + sorted[half] + 1)",
     "偶数個の中央値で2で割り忘れる"),
    ("summaryCoversEveryDay", "summarize-inflow.qnt", "summarize-inflow.qnt",
     "days: days.length(),",
     "days: days.length() - 1,",
     "集計した日数を1日少なく数える"),
    ("inconsistentDaysAreRejected", "summarize-inflow.qnt", "summarize-inflow.qnt",
     "if (firstBad >= 0) Err(InconsistentDay(firstBad)) else Ok(days)",
     "if (firstBad > 0) Err(InconsistentDay(firstBad)) else Ok(days)",
     "1日目の件数の食い違いを見逃す"),
    ("queryChangesNothing", "summarize-inflow.qnt", "summarize-inflow.qnt",
     "action runSummarizeInflow: bool = all {\n    daily' = daily,",
     "action runSummarizeInflow: bool = all {\n    daily' = [],",
     "集計のあとに日ごとの件数を消す"),

    # --- 今回足した性質と、広げた性質 ---
    ("everyItemInExactlyOnePlace", "decision-queue.qnt", "queue.qnt",
     "pure def isKnown(d: Db, id: ItemId): bool = placesOf(d, id) > 0",
     "pure def isKnown(d: Db, id: ItemId): bool = d.queue.select(element => element.id == id).length() > 0",
     "取り込みがキューだけを見て、確定済み・猶予中・解消済みの項目を足し直す"),
    ("noLostLinearNotifications", "decision-queue.qnt", "ingest-linear.qnt",
     "{ db: { ...added.db, linearCursor: last }, events: added.events }",
     "{ db: { ...added.db, linearCursor: last + 1 }, events: added.events }",
     "カーソルを読んだ最後の通知の次まで進める（1件飛ばす）"),
    ("resolvedWaitsLeaveTheQueue", "decision-queue.qnt", "ingest-hermes.qnt",
     "snoozed: db.snoozed.select(s => s.item.id != id),",
     "snoozed: db.snoozed,",
     "解消された待ちを、スヌーズ中から外さない"),
    ("resolvedWaitsLeaveTheQueue", "decision-queue.qnt", "queue.qnt",
     "if (db.resolvedWaits.contains(p.item.id)) { ...db, dismissed: db.dismissed.union(Set(p.item.id)) }",
     "if (false) { ...db, dismissed: db.dismissed.union(Set(p.item.id)) }",
     "猶予中に解消された待ちのスヌーズを、確定でスヌーズ中に入れる（検査で見つけた不具合を戻す）"),
    ("noReplyToResolvedWait", "decision-queue.qnt", "apply-to-source.qnt",
     "else if (db.resolvedWaits.contains(entry.itemId))",
     "else if (false)",
     "解消済みかを見ずに Hermes に返事を送る"),
    ("reflectedOnlyAfterDelivery", "decision-queue.qnt", "apply-to-source.qnt",
     "| HermesUnreachable => { db: { ...db, log: setReflection(db.log, request.entryId, SendFailed) }, events: [] }",
     "| HermesUnreachable => { db: { ...db, log: setReflection(db.log, request.entryId, Reflected) }, events: [] }",
     "届かなかったのに「届いた」と記録する"),
    ("nothingIsSentExceptToHermes", "decision-queue.qnt", "apply-to-source.qnt",
     (("if (entry.source == Hermes) match entry.operation {", "if (true) match entry.operation {"),
      ("| _ => NoSend\n      }\n    } else NoSend", "| _ => SendToHermes(PromptReply(\"done\"))\n      }\n    } else NoSend")),
     None,
     "ソースを見ずに、完了も元のサービスに返す（Linear の既読化を入れる）"),
    ("hermesGetsAtMostOneReplyPerEntry", "decision-queue.qnt", "apply-to-source.qnt",
     "pure def idempotencyKey(entry: LogEntry): int = entry.id",
     "pure def idempotencyKey(entry: LogEntry): int = if (entry.reflection == SendFailed) entry.id + 100 else entry.id",
     "送り直すときに新しい input_id を作る"),
    ("proposalsComeFromItemKind", "decision-queue.qnt", "propose-action.qnt",
     "if (not(actionsFor(target.kind).contains(s.kind))) Err(ActionNotInTable)",
     "if (false) Err(ActionNotInTable)",
     "表にない操作の提案も受け取る"),
    ("proposalsNeverActOnTheirOwn", "decision-queue.qnt", "propose-action.qnt",
     "| Ok(proposal) => Ok({ db: { ...db, proposals: db.proposals.put(id, Proposed(proposal)) }, events: [] })",
     "| Ok(proposal) => Ok(if (proposal.kind == MarkDone) startGrace({ ...db, proposals: db.proposals.put(id, Proposed(proposal)) }, target, Act({ kind: MarkDone, content: NoContent }), NoDialogNeeded, ByProposal(proposal), 0) else { db: { ...db, proposals: db.proposals.put(id, Proposed(proposal)) }, events: [] })",
     "片付けの提案は承認を待たずに猶予を始める"),
    ("acceptedProposalIsWhatWasProposed", "decision-queue.qnt", "accept-proposal.qnt",
     "Ok(CA::decideConfirmation(db, target, p.kind, p.content, ByProposal(p), now))",
     "Ok(CA::decideConfirmation(db, target, p.kind, match target.draft { | DraftText(t) => if (p.kind == SendReply) ReplyBody(t) else p.content | NoDraft => p.content }, ByProposal(p), now))",
     "提案を承認したのに、今の下書きから本文を作る"),
    ("destructiveAllowAlwaysConfirmed", "decision-queue.qnt", "accept-proposal.qnt",
     "Ok(CA::decideConfirmation(db, target, p.kind, p.content, ByProposal(p), now))",
     "Ok(startGrace(db, target, Act({ kind: p.kind, content: p.content }), NoDialogNeeded, ByProposal(p), now))",
     "提案を承認したら確認を飛ばす"),
    ("linearTodoOnlyOnLinearItems", "decision-queue.qnt", "propose-action.qnt",
     "note: shapeNote(target, s.note) })",
     "note: s.note })",
     "Linear でやることを、どの項目の提案にも残す"),
    ("remakeNeedsCorrection", "decision-queue.qnt", "remake-proposal.qnt",
     "if (isBlank(text)) Err(BlankCorrection)",
     "if (text == \"\") Err(BlankCorrection)",
     "空白だけの直しの文章で作り直せる"),
    ("skipChangesOnlyOrder", "decision-queue.qnt", "skip-item.qnt",
     "else Ok({ db: { ...db, queue:",
     "else Ok({ db: { ...finalizeCurrent(db).db, queue:",
     "後回しで、前の猶予中の操作を確定する（次の操作と取り違える）"),
    ("repliesAreNeverBlank", "decision-queue.qnt", "choose-action.qnt",
     "if (isBlank(text)) Err(BlankInstruction)",
     "if (text == \"\") Err(BlankInstruction)",
     "空白だけの次の指示を送れる"),

    # --- 3 回目（Slack）で足した性質と、広げた性質 ---
    ("slackPostsAtMostOncePerEntry", "decision-queue.qnt", "apply-to-source.qnt",
     "    else if (entry.reflection == Unconfirmed) SlackCheckFirst(request)\n",
     "    else if (false) SlackCheckFirst(request)\n",
     "送りかけた記録を、確かめずに送り直す"),
    ("slackPostsAtMostOncePerEntry", "decision-queue.qnt", "apply-to-source.qnt",
     "SlackSendNow({ saved: { db: { ...db, log: setReflection(db.log, entry.id, Unconfirmed) }, events: [] }, request: request })",
     "SlackSendNow({ saved: { db: db, events: [] }, request: request })",
     "送る前に何も保存しない（Hermes と同じにする。記録の前に落ちると、送り直しで二重に届く）"),
    ("slackRecordsMatchSlack", "decision-queue.qnt", "apply-to-source.qnt",
     "| SlackOutcomeUnknown => { db: settle(db, request.entryId, Unconfirmed), events: [] }",
     "| SlackOutcomeUnknown => { db: settle(db, request.entryId, SendFailed), events: [] }",
     "時間切れを「送れなかった」と記録する"),
    ("reflectedOnlyAfterDelivery", "decision-queue.qnt", "apply-to-source.qnt",
     "| SlackNotPosted => { db: settle(db, request.entryId, SendFailed), events: [] }",
     "| SlackNotPosted => { db: settle(db, request.entryId, Reflected), events: [] }",
     "Slack に投稿できなかったのに「届いた」と記録する"),
    ("noReplyToResolvedWait", "decision-queue.qnt", "apply-to-source.qnt",
     "    else if (db.resolvedWaits.contains(request.itemId))\n",
     "    else if (false)\n",
     "Slack 側で答え済みかを見ずに Slack に送る"),
    ("slackGetsOnlyRepliesAndReactions", "decision-queue.qnt", "apply-to-source.qnt",
     "          | MarkDone => NoSend\n",
     "          | MarkDone => SendToSlack(PostReply(\"done\"))\n",
     "完了でも Slack に「done」と返す"),
    ("slackMessagesNeverLostOrDoubled", "decision-queue.qnt", "ingest-slack.qnt",
     "    else if (isPendingFor(db, m.conversation)) Err(SlackItemBusy)\n",
     "    else if (isPendingFor(db, m.conversation)) Ok({ db: { ...db, slackCovered: db.slackCovered.put(m.conversation, m.ts) }, events: [] })\n",
     "猶予中の会話のメッセージを、項目にせずにカーソルだけ進める（そのメッセージを落とす）"),
    ("slackMessagesNeverLostOrDoubled", "decision-queue.qnt", "ingest-slack.qnt",
     "    else if (isPendingFor(db, m.conversation)) Err(SlackItemBusy)\n",
     "",
     "猶予中の会話に、2つ目の項目を作る"),
    ("slackResolvedOnlyWhenAnswered", "decision-queue.qnt", "ingest-slack.qnt",
     "    else if (latestOf(openItems[0]) > upTo) Err(NewerMessageWaiting)\n",
     "",
     "答えた後の新しいメッセージを見ずに、待ちを解消にする"),
    ("reactionsComeFromAllowedSet", "decision-queue.qnt", "choose-action.qnt",
     "if (SLACK_REACTIONS.contains(name)) Ok(Reaction(name)) else Err(ReactionNotOffered)",
     "Ok(Reaction(name))",
     "選べない絵文字でもリアクションできる"),
    ("reactionsComeFromAllowedSet", "decision-queue.qnt", "queue.qnt",
     "        | Reaction(name) => SLACK_REACTIONS.contains(name)\n",
     "        | Reaction(name) => true\n",
     "AI が提案した、選べない絵文字のリアクションを受け取る"),
    ("slackDecisionsSeeLatestMessage", "decision-queue.qnt", "ingest-slack.qnt",
     "        proposals: updated.foldl(db.proposals, (ps, element) => ps.put(element.id, NoProposal)),\n",
     "",
     "新しいメッセージが来ても、古いメッセージに向けた提案を残す"),
    ("slackDecisionsSeeLatestMessage", "decision-queue.qnt", "ingest-slack.qnt",
     "        awaiting: match db.awaiting { | Showing(preview) => if (isFor(preview.item, m.conversation)) NoDialog else db.awaiting | NoDialog => NoDialog },\n",
     "",
     "新しいメッセージが来ても、開いていた確認ダイアログをそのままにする"),
    ("slackReconnectKeepsTheAccount", "decision-queue.qnt", "reconnect-source.qnt",
     "| ConnectedAs(account) => if (account == owner) Ok(db.slackAccount) else Err(DifferentSlackAccount)",
     "| ConnectedAs(account) => Ok(ConnectedAs(owner))",
     "別の人の Slack のトークンを貼っても再接続を通す"),
]


def apply_mutation(src, old, new):
    pairs = old if isinstance(old, tuple) else ((old, new),)
    for o, n in pairs:
        count = src.count(o)
        if count != 1:
            return None, count
        src = src.replace(o, n)
    return src, 1


def declared(spec, keyword):
    """Names declared with `keyword` (observation / run) in a spec file."""
    with open(os.path.join(SPECS, spec), encoding="utf-8") as fh:
        return re.findall(r"^\s*" + keyword + r"\s+(\w+)", fh.read(), re.M)


def main():
    ok = True
    section("typecheck")
    for f in FILES:
        code, text = quint(["typecheck", f], SPECS)
        print(f"{f}: {'ok' if code == 0 else 'FAILED'}")
        if code != 0:
            ok = False
            print(text)

    for spec in ["decision-queue.qnt", "summarize-inflow.qnt"]:
        section(f"test {spec}")
        code, text = quint(["test", spec], SPECS)
        print(text)
        ok = ok and code == 0
        missing = [r for r in declared(spec, "run") if not re.search(r"ok " + r + r" passed [1-9]", text)]
        if missing:
            ok = False
            print(f"SCENARIOS NOT REPORTED AS PASSING: {missing}")
        args = RUN_ARGS_BY_SPEC.get(spec, RUN_ARGS)
        section(f"run {spec} {' '.join(args)}")
        code, text = quint(["run", spec] + args, SPECS)
        summary = text[text.find("[ok]"):] if "[ok]" in text else text[-4000:]
        print(summary)
        ok = ok and code == 0 and "[ok]" in text
        counts = dict(re.findall(r"^(\w+) was observed in (\d+) trace", text, re.M))
        unreached = [o for o in declared(spec, "observation") if int(counts.get(o, "0")) == 0]
        if unreached:
            ok = False
            print(f"OBSERVATIONS REACHED BY ZERO TRACES: {unreached}")
        else:
            print(f"every observation reached ({len(counts)} observations)")

    section("mutations: break each invariant once (expect a violation)")
    for invariant, spec, target, old, new, what in MUTATIONS:
        tmp = tempfile.mkdtemp(prefix="kuvert-mut-")
        try:
            for f in FILES:
                shutil.copy(os.path.join(SPECS, f), tmp)
            path = os.path.join(tmp, target)
            with open(path, encoding="utf-8") as fh:
                src = fh.read()
            mutated, count = apply_mutation(src, old, new)
            if mutated is None:
                print(f"{invariant}: MUTATION NOT APPLIED ({count} matches in {target})")
                ok = False
                continue
            with open(path, "w", encoding="utf-8") as fh:
                fh.write(mutated)
            code, text = quint(["run", spec, "--invariant", invariant] + MUTATION_ARGS_BY_SPEC.get(spec, MUTATION_ARGS), tmp)
            violated = "[violation]" in text
            first = next((l for l in text.splitlines() if "violation" in l.lower()), text.strip().splitlines()[-1] if text.strip() else "")
            print(f"{invariant}: {'violated as expected' if violated else 'NOT VIOLATED'} | {what} | {first.strip()}", flush=True)
            if not violated:
                ok = False
                print(text[-3000:])
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    section("result")
    print("ALL CHECKS PASSED" if ok else "SOME CHECKS FAILED")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
