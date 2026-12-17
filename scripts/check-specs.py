"""Check the kuvert decision-queue specs: typecheck, test, run, then break each invariant once.

Usage (from any folder):  python scripts/check-specs.py
Needs Node.js (npx). The last line is ALL CHECKS PASSED or SOME CHECKS FAILED (exit code 1).
Each mutation edits a copy of docs/workflows in a temp folder, so the specs are never changed.
"""
import os
import shutil
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SPECS = os.path.join(ROOT, "docs", "workflows")
QUINT = ["npx", "-y", "@informalsystems/quint@0.35.0"]
RUN_ARGS = ["--max-steps=30", "--max-samples=20000"]
SHELL = os.name == "nt"  # npx is a .cmd on Windows

FILES = [
    "queue.qnt", "choose-action.qnt", "snooze-item.qnt", "answer-confirmation.qnt",
    "undo-pending-action.qnt", "finalize-pending-action.qnt", "wake-snoozed-items.qnt",
    "reconnect-source.qnt", "decision-queue.qnt", "summarize-inflow.qnt",
]


def quint(args, cwd):
    out = subprocess.run(QUINT + args, cwd=cwd, capture_output=True, text=True, encoding="utf-8", shell=SHELL)
    text = "\n".join(line for line in (out.stdout + out.stderr).splitlines() if "npm notice" not in line)
    return out.returncode, text


def section(title):
    print("\n" + "=" * 70 + "\n" + title + "\n" + "=" * 70, flush=True)


# (invariant to break, spec, file, old, new, what the mutation does)
MUTATIONS = [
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
     "queue: insertAt(db.queue, p.index, p.item),",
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
    ("auditNeverClaimsReflected", "decision-queue.qnt", "queue.qnt",
     "reflection: NotReflected,",
     "reflection: Reflected,",
     "猶予を始めた記録を反映済みにする"),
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
]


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
        section(f"run {spec} {' '.join(RUN_ARGS)}")
        code, text = quint(["run", spec] + RUN_ARGS, SPECS)
        summary = text[text.find("[ok]"):] if "[ok]" in text else text[-4000:]
        print(summary)
        ok = ok and code == 0

    section("mutations: break each invariant once (expect a violation)")
    for invariant, spec, target, old, new, what in MUTATIONS:
        tmp = tempfile.mkdtemp(prefix="kuvert-mut-")
        try:
            for f in FILES:
                shutil.copy(os.path.join(SPECS, f), tmp)
            path = os.path.join(tmp, target)
            with open(path, encoding="utf-8") as fh:
                src = fh.read()
            count = src.count(old)
            if count != 1:
                print(f"{invariant}: MUTATION NOT APPLIED ({count} matches in {target})")
                ok = False
                continue
            with open(path, "w", encoding="utf-8") as fh:
                fh.write(src.replace(old, new))
            code, text = quint(["run", spec, "--invariant", invariant] + RUN_ARGS, tmp)
            violated = "[violation]" in text
            first = next((l for l in text.splitlines() if "violation" in l.lower()), text.strip().splitlines()[-1] if text.strip() else "")
            print(f"{invariant}: {'violated as expected' if violated else 'NOT VIOLATED'} | {what} | {first.strip()}")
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
