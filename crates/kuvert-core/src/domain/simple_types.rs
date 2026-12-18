//! 制約付きの単純型（newtype とスマートコンストラクタ）。
//!
//! 文書: docs/glossary.md、docs/workflows/README.md（Rust への対応）
//! 仕様: docs/workflows/queue.qnt（ItemId, EntryId, Time, GRACE_CHOICES, isBlank, ModelId, DEFAULT_MODEL）、
//!       ingest-linear.qnt（linearCursor）、apply-to-source.qnt（idempotencyKey）、
//!       docs/workflows/summarize-inflow.qnt（Share の Percent）

use std::fmt;

/// 単純型を作れなかった理由
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValidationError {
    /// 空か空白だけ
    Blank(&'static str),
    /// 決まった範囲・選択肢の外
    OutOfRange(&'static str, u64),
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ValidationError::Blank(what) => write!(f, "{what} is blank"),
            ValidationError::OutOfRange(what, value) => write!(f, "{what} out of range: {value}"),
        }
    }
}

/// 項目 ID（ItemId）。空でない
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ItemId(String);

impl ItemId {
    pub fn parse(raw: &str) -> Result<ItemId, ValidationError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            Err(ValidationError::Blank("ItemId"))
        } else {
            Ok(ItemId(trimmed.to_string()))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 時刻（Time）。エポックからのミリ秒。現在時刻は依存（Clock）が答える
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(u64);

impl Timestamp {
    pub const fn from_millis(ms: u64) -> Timestamp {
        Timestamp(ms)
    }

    pub const fn from_secs(secs: u64) -> Timestamp {
        Timestamp(secs.saturating_mul(1000))
    }

    pub const fn millis(self) -> u64 {
        self.0
    }

    pub const fn plus_secs(self, secs: u64) -> Timestamp {
        Timestamp(self.0.saturating_add(secs.saturating_mul(1000)))
    }

    pub const fn plus_millis(self, ms: u64) -> Timestamp {
        Timestamp(self.0.saturating_add(ms))
    }
}

/// 取り消しの猶予（Grace）。5・10・30 秒のどれか（GRACE_CHOICES）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grace {
    FiveSeconds,
    TenSeconds,
    ThirtySeconds,
}

impl Grace {
    pub const ALL: [Grace; 3] = [Grace::FiveSeconds, Grace::TenSeconds, Grace::ThirtySeconds];

    pub const fn seconds(self) -> u64 {
        match self {
            Grace::FiveSeconds => 5,
            Grace::TenSeconds => 10,
            Grace::ThirtySeconds => 30,
        }
    }

    pub fn from_seconds(secs: u64) -> Result<Grace, ValidationError> {
        match secs {
            5 => Ok(Grace::FiveSeconds),
            10 => Ok(Grace::TenSeconds),
            30 => Ok(Grace::ThirtySeconds),
            other => Err(ValidationError::OutOfRange("Grace", other)),
        }
    }
}

/// 返信の本文（ReplyText）。空でも空白だけでもない（isBlank の逆）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyText(String);

impl ReplyText {
    pub fn parse(raw: &str) -> Result<ReplyText, ValidationError> {
        non_blank(raw, "ReplyText").map(ReplyText)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// パーセント（Percent）。0〜100 の整数
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Percent(u8);

impl Percent {
    pub fn parse(value: u64) -> Result<Percent, ValidationError> {
        u8::try_from(value)
            .ok()
            .filter(|v| *v <= 100)
            .map(Percent)
            .ok_or(ValidationError::OutOfRange("Percent", value))
    }

    pub const fn value(self) -> u8 {
        self.0
    }

    /// 100 を超える値は 100 にする（集計の中で、0〜100 に収まると分かっている値に使う）
    pub(crate) const fn saturating(value: u64) -> Percent {
        if value > 100 {
            Percent(100)
        } else {
            Percent(value as u8)
        }
    }
}

/// 信頼できない本文（UntrustedText）。通知の本文。表示するときだけ取り出し、どの判断の関数も引数に取らない
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UntrustedText(String);

impl UntrustedText {
    pub fn new(raw: impl Into<String>) -> UntrustedText {
        UntrustedText(raw.into())
    }

    /// 画面に出すときだけ使う
    pub fn for_display(&self) -> &str {
        &self.0
    }
}

/// 監査ログの記録 ID（EntryId）。記録の順番（0 から）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntryId(usize);

impl EntryId {
    pub(crate) const fn next_after(len: usize) -> EntryId {
        EntryId(len)
    }

    pub const fn value(self) -> usize {
        self.0
    }
}

/// 空でも空白だけでもない文（ReplyText・InstructionText・CorrectionText の共通の検査。queue.qnt の isBlank の逆）
fn non_blank(raw: &str, what: &'static str) -> Result<String, ValidationError> {
    if raw.trim().is_empty() {
        Err(ValidationError::Blank(what))
    } else {
        Ok(raw.to_string())
    }
}

/// エージェントへの次の指示（InstructionText）。空でも空白だけでもない
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstructionText(String);

impl InstructionText {
    pub fn parse(raw: &str) -> Result<InstructionText, ValidationError> {
        non_blank(raw, "InstructionText").map(InstructionText)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 直しの文章（CorrectionText）。提案を作り直すときに自分が書く。空でも空白だけでもない
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CorrectionText(String);

impl CorrectionText {
    pub fn parse(raw: &str) -> Result<CorrectionText, ValidationError> {
        non_blank(raw, "CorrectionText").map(CorrectionText)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 提案を作るモデル（ModelId）。空でない。既定は claude-opus-5-5（A2）
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ModelId(String);

impl ModelId {
    pub const DEFAULT: &'static str = "claude-opus-5-5";

    pub fn parse(raw: &str) -> Result<ModelId, ValidationError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            Err(ValidationError::Blank("ModelId"))
        } else {
            Ok(ModelId(trimmed.to_string()))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for ModelId {
    fn default() -> ModelId {
        ModelId(ModelId::DEFAULT.to_string())
    }
}

/// Linear の読み取りのカーソル（LinearCursor）。この更新時刻までの通知は処理した（kuvert の中だけにある）
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LinearCursor(Timestamp);

impl LinearCursor {
    pub const fn at(updated_at: Timestamp) -> LinearCursor {
        LinearCursor(updated_at)
    }

    pub const fn updated_at(self) -> Timestamp {
        self.0
    }
}

/// 冪等キー（IdempotencyKey）。監査ログの記録から決まり、送り直しても変わらない（prompt.submit の input_id）
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct IdempotencyKey(String);

impl IdempotencyKey {
    /// 記録 ID と項目 ID から作る（項目 ID は待ちごとに違うので、保存先を作り直しても重ならない）
    pub fn of(entry: EntryId, item: &ItemId) -> IdempotencyKey {
        IdempotencyKey(format!("kuvert-{}-{}", item.as_str(), entry.value()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_constructors_reject_what_the_spec_rejects() {
        assert!(ItemId::parse("  ").is_err());
        assert_eq!(ItemId::parse(" gh-1 ").map(|i| i.0), Ok("gh-1".to_string()));
        assert!(ReplyText::parse("").is_err());
        assert!(ReplyText::parse("  \n").is_err());
        assert!(ReplyText::parse("OK").is_ok());
        assert!(InstructionText::parse(" \t").is_err());
        assert!(CorrectionText::parse("").is_err());
        assert!(ModelId::parse(" ").is_err());
        assert_eq!(ModelId::default().as_str(), "claude-opus-5-5");
        assert!(Percent::parse(101).is_err());
        assert_eq!(Percent::parse(100).map(Percent::value), Ok(100));
        assert!(Grace::from_seconds(7).is_err());
        assert_eq!(Grace::from_seconds(30), Ok(Grace::ThirtySeconds));
    }
}
