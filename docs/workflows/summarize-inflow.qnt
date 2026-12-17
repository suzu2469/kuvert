// 流入を集計する（SummarizeInflow）の形式仕様
//
// 流れの説明は summarize-inflow.md。モックの renderMetrics（design/app.js）の数字の決め方を書いた。
// 検査（このフォルダーで実行する）:
//   quint typecheck summarize-inflow.qnt
//   quint test summarize-inflow.qnt
//   quint run summarize-inflow.qnt --max-steps=30 --max-samples=20000
//
// 仕様に書いたこと / 書かなかったこと:
// - 日ごとの件数（DayCount）は取り込みが記録する（範囲の外）。ここでは読むだけの状態（var daily）にし、
//   記録が1日増えることを世界の変化として書いた。
// - 「1 日平均」の小数の表示（toFixed(1)）は画面の仕事。ここでは合計と日数を返す。
// - 「受信箱ゼロまで」の分はサンプルの固定値（baselineInboxZeroMin）で、計算がないので書かない。
// - 割合と中央値の端数は四捨五入（0.5 は切り上げ。モックの Math.round と同じ。件数は 0 以上なので向きの違いは出ない）。
module summarizeInflow {

  type Result[ok, err] = Ok(ok) | Err(err)

  // =====================================================================
  // データ（data）
  // =====================================================================

  type Source = GitHub | Gmail | Slack | Linear | ClaudeCode | Hermes

  /// 1日の流入（DayCount）= 合計 AND 要対応 AND 対象単位に束ねた件数 AND ソースごとの件数
  type DayCount = { total: int, needs: int, targets: int, bySource: Source -> int }

  /// 割合（Share）= パーセント（0〜100 の整数）OR 割合なし（分母が0）
  type Share = Percent(int) | NoShare

  type SourceSummary = { total: int, share: Share }

  /// 流入の集計（InflowSummary）
  type InflowSummary = {
    days: int,
    medianTotal: int,
    needsShare: Share,
    medianNeeds: int,
    medianTargets: int,
    perSource: Source -> SourceSummary,
  }

  /// 失敗 = 集計する日がない OR 件数が合わない日がある（何日目か。0 から）
  type SummarizeInflowError = NoDays | InconsistentDay(int)

  pure val SOURCES: Set[Source] = Set(GitHub, Gmail, Slack, Linear, ClaudeCode, Hermes)

  // =====================================================================
  // ステップ（substep）。文書と同じ名前・同じ順番
  // =====================================================================

  /// 1日の件数が合っているか: ソースごとの件数の和 = 合計、要対応 ≦ 合計、束ねた件数 ≦ 合計、どれも 0 以上
  pure def isConsistent(day: DayCount): bool = and {
    SOURCES.fold(0, (sum, s) => sum + day.bySource.get(s)) == day.total,
    SOURCES.forall(s => day.bySource.get(s) >= 0),
    0 <= day.needs, day.needs <= day.total,
    0 <= day.targets, day.targets <= day.total,
  }

  /// ステップ1: 日ごとの件数を確かめる（ValidateDays）。日がなければ NoDays、合わない日があれば最初のその日
  pure def validateDays(days: List[DayCount]): Result[List[DayCount], SummarizeInflowError] =
    if (days == []) Err(NoDays)
    else {
      val firstBad = range(0, days.length()).foldl(-1, (found, i) => if (found < 0 and not(isConsistent(days[i]))) i else found)
      if (firstBad >= 0) Err(InconsistentDay(firstBad)) else Ok(days)
    }

  pure def insertSorted(xs: List[int], x: int): List[int] = {
    val at = xs.indices().filter(j => xs[j] < x).size()
    xs.slice(0, at).append(x).concat(xs.slice(at, xs.length()))
  }

  pure def sortInts(xs: List[int]): List[int] = xs.foldl([], (sorted, x) => insertSorted(sorted, x))

  /// 中央値（Median）。偶数個なら真ん中の2つの平均を四捨五入
  pure def median(xs: List[int]): int = {
    val sorted = sortInts(xs)
    val half = sorted.length() / 2
    if (sorted.length() % 2 == 1) sorted[half]
    else (sorted[half - 1] + sorted[half] + 1) / 2
  }

  /// part / total のパーセントを四捨五入（total > 0）
  pure def percentRounded(part: int, total: int): int = (part * 200 + total) / (2 * total)

  /// 割合を作る。分母が0なら割合なし（モックは NaN% を出す）
  pure def shareOf(part: int, total: int): Share =
    if (total == 0) NoShare else Percent(percentRounded(part, total))

  pure def sumOf(days: List[DayCount], f: DayCount => int): int = days.foldl(0, (sum, day) => sum + f(day))

  /// ステップ2: 集計する（Summarize）
  pure def summarize(days: List[DayCount]): InflowSummary = {
    val total = sumOf(days, day => day.total)
    {
      days: days.length(),
      medianTotal: median(days.foldl([], (xs, day) => xs.append(day.total))),
      needsShare: shareOf(sumOf(days, day => day.needs), total),
      medianNeeds: median(days.foldl([], (xs, day) => xs.append(day.needs))),
      medianTargets: median(days.foldl([], (xs, day) => xs.append(day.targets))),
      perSource: SOURCES.mapBy(s => {
        val sourceTotal = sumOf(days, day => day.bySource.get(s))
        { total: sourceTotal, share: shareOf(sourceTotal, total) }
      }),
    }
  }

  /// 流入を集計する（SummarizeInflow）: 日ごとの件数を確かめる → 集計する
  pure def summarizeInflow(days: List[DayCount]): Result[InflowSummary, SummarizeInflowError] =
    match validateDays(days) {
      | Err(error) => Err(error)
      | Ok(valid) => Ok(summarize(valid))
    }

  // =====================================================================
  // 読むだけの状態（日ごとの件数）。集計は何も保存しない
  // =====================================================================

  var daily: List[DayCount]

  // 検査のための記録（実装にはない）
  type LastRun = NotRunYet | DayRecorded | Summarized(InflowSummary) | Rejected(SummarizeInflowError)
  var lastRun: LastRun
  var dailyBefore: List[DayCount]

  action init = all { daily' = [], lastRun' = NotRunYet, dailyBefore' = [] }

  /// 1回の集計。日ごとの件数を読むだけで、何も書き込まない
  action runSummarizeInflow: bool = all {
    daily' = daily,
    dailyBefore' = daily,
    lastRun' = match summarizeInflow(daily) {
      | Ok(summary) => Summarized(summary)
      | Err(error) => Rejected(error)
    },
  }

  /// 世界の変化: 取り込みが1日分の件数を記録する（ときどき合わない件数も来る）
  action recordDay(day: DayCount): bool = all {
    daily' = daily.append(day),
    dailyBefore' = daily,
    lastRun' = DayRecorded,
  }

  action step = any {
    runSummarizeInflow,
    {
      nondet github = 0.to(3).oneOf()
      nondet gmail = 0.to(3).oneOf()
      nondet slack = 0.to(2).oneOf()
      nondet needs = 0.to(9).oneOf()
      nondet targets = 0.to(9).oneOf()
      nondet roll = 0.to(9).oneOf()
      val bySource = Map(GitHub -> github, Gmail -> gmail, Slack -> slack, Linear -> 0, ClaudeCode -> 0, Hermes -> 0)
      val sum = github + gmail + slack
      // 10回に1回、ソースごとの和と合わない合計が来る
      val total = if (roll > 0) sum else sum + 1
      recordDay({
        total: total,
        needs: if (needs > total) total else needs,
        targets: if (targets > total) total else targets,
        bySource: bySource,
      })
    },
  }

  // =====================================================================
  // 守る性質（invariant）
  // =====================================================================

  pure def summarizedWith(last: LastRun, p: InflowSummary => bool): bool =
    match last {
      | Summarized(summary) => p(summary)
      | NotRunYet => true
      | DayRecorded => true
      | Rejected(_) => true
    }

  pure def shareMatches(share: Share, part: int, total: int): bool =
    match share {
      | NoShare => total == 0
      | Percent(p) => and { total > 0, 0 <= p, p <= 100, 2 * p * total > 200 * part - total, 2 * p * total <= 200 * part + total }
    }

  /// 集計は何も保存しない
  invariant queryChangesNothing =
    match lastRun {
      | Summarized(_) => daily == dailyBefore
      | Rejected(_) => daily == dailyBefore
      | NotRunYet => true
      | DayRecorded => true
    }

  /// 割合は、部分 ÷ 合計のパーセントを四捨五入したもの。合計が0のときだけ割合なし
  invariant shareIsPercentOfTotal = summarizedWith(lastRun, summary => and {
    shareMatches(summary.needsShare, sumOf(daily, day => day.needs), sumOf(daily, day => day.total)),
    SOURCES.forall(s => shareMatches(summary.perSource.get(s).share, summary.perSource.get(s).total, sumOf(daily, day => day.total))),
  })

  /// 中央値は最小と最大の間にあり、半分以上の日がそれ以下、半分以上の日がそれ以上
  invariant medianIsWithinRange = summarizedWith(lastRun, summary => {
    val totals = daily.foldl([], (xs, day) => xs.append(day.total))
    val n = totals.length()
    and {
      2 * totals.select(x => x <= summary.medianTotal).length() >= n,
      2 * totals.select(x => x >= summary.medianTotal).length() >= n,
    }
  })

  /// 集計はすべての日を数え、ソースごとの合計の和は全体の合計と同じ
  invariant summaryCoversEveryDay = summarizedWith(lastRun, summary => and {
    summary.days == daily.length(),
    SOURCES.fold(0, (sum, s) => sum + summary.perSource.get(s).total) == sumOf(daily, day => day.total),
  })

  /// 件数が合わない日があれば集計しない（その日の番号を返す）
  invariant inconsistentDaysAreRejected =
    match lastRun {
      | Summarized(_) => daily.foldl(true, (ok, element) => ok and isConsistent(element))
      | Rejected(error) => match error {
        | InconsistentDay(i) => not(isConsistent(daily[i]))
        | NoDays => daily == []
      }
      | NotRunYet => true
      | DayRecorded => true
    }

  pure def isInconsistentDay(error: SummarizeInflowError): bool =
    match error {
      | InconsistentDay(_) => true
      | NoDays => false
    }

  observation summarizedWithShare = match lastRun { | Summarized(s) => s.needsShare != NoShare | _ => false }
  observation summarizedAllZero = match lastRun { | Summarized(s) => s.needsShare == NoShare | _ => false }
  observation summarizedEvenDays = match lastRun { | Summarized(s) => s.days % 2 == 0 | _ => false }
  observation rejectedNoDays = lastRun == Rejected(NoDays)
  observation rejectedInconsistent = match lastRun { | Rejected(error) => isInconsistentDay(error) | _ => false }

  // =====================================================================
  // シナリオ（run）
  // =====================================================================

  pure def dayOf(total: int, needs: int, targets: int): DayCount = {
    total: total, needs: needs, targets: targets,
    bySource: Map(GitHub -> total, Gmail -> 0, Slack -> 0, Linear -> 0, ClaudeCode -> 0, Hermes -> 0),
  }

  /// 偶数日の中央値は真ん中の2日の平均、割合は四捨五入
  run evenDaysMedianAndShareTest =
    init
      .then(recordDay(dayOf(10, 2, 4)))
      .then(recordDay(dayOf(21, 3, 8)))
      .then(runSummarizeInflow)
      .expect(match lastRun {
        | Summarized(s) => and {
          s.days == 2,
          s.medianTotal == 16,
          s.needsShare == Percent(16),
          s.medianTargets == 6,
          s.perSource.get(GitHub) == { total: 31, share: Percent(100) },
          s.perSource.get(Gmail) == { total: 0, share: Percent(0) },
        }
        | _ => false
      })

  /// 奇数日の中央値は真ん中の日
  run oddDaysMedianTest =
    init
      .then(recordDay(dayOf(3, 0, 0)))
      .then(recordDay(dayOf(1, 0, 0)))
      .then(recordDay(dayOf(2, 0, 0)))
      .then(runSummarizeInflow)
      .expect(match lastRun { | Summarized(s) => s.medianTotal == 2 | _ => false })

  /// 流入が0件なら割合なし（モックは NaN% を表示する）
  run zeroInflowHasNoShareTest =
    init
      .then(recordDay(dayOf(0, 0, 0)))
      .then(runSummarizeInflow)
      .expect(match lastRun { | Summarized(s) => s.needsShare == NoShare and s.perSource.get(GitHub).share == NoShare | _ => false })

  /// 日がなければ集計しない
  run noDaysTest = init.then(runSummarizeInflow).expect(lastRun == Rejected(NoDays))

  /// ソースごとの件数の和が合計と合わない日があれば、その日の番号で失敗する
  run inconsistentDayTest =
    init
      .then(recordDay(dayOf(4, 1, 1)))
      .then(recordDay({ ...dayOf(4, 1, 1), total: 5 }))
      .then(runSummarizeInflow)
      .expect(lastRun == Rejected(InconsistentDay(1)))
}
