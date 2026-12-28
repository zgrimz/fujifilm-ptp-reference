//! What a map's Monochromatic Color tests found, one axis at a time.
//!
//! A bank takes a toning write only under a monochrome film simulation that offers toning (record
//! `docs/04-custom-slots.md#why-a-write-is-refused`). The record doesn't say what else a body may
//! need, so a map runs each axis as tests that differ in one condition:
//!
//! - **A**: the bank at ACROS, the live film simulation (`0xD001`) left as it is.
//! - **B**: A after a new session. This tool can't run it by itself: where it opens sessions it
//!   opens one before every download, and elsewhere the driver owns the session.
//! - **C**: A with the live film simulation set to ACROS as well, run only when the camera
//!   refused A's probe.
//!
//! Each test starts with a probe, one write a step from what the axis holds. The sweep follows
//! only a probe the camera took.

use serde_json::{Value, json};

use crate::bank::code_name;
use crate::live::HeldBack;
use crate::ptp::ResponseCode;

/// How the camera answered a probe, and what its settings file showed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe {
    /// Answered OK and read back, and bytes of the settings file changed with the write and
    /// changed back when the axis was put back.
    Mapped,
    /// Answered OK and read back, and no byte of the settings file did that.
    NotInFile,
    /// Answered OK and read back as another value.
    NotReadBack,
    Refused(ResponseCode),
}

impl Probe {
    /// The result as `steps.json` records it.
    pub fn name(self) -> &'static str {
        match self {
            Probe::Mapped => "mapped",
            Probe::NotInFile => "accepted, no change in the file",
            Probe::NotReadBack => "not read back",
            Probe::Refused(_) => "refused",
        }
    }

    /// Whether the camera took the value: it answered OK and read it back.
    pub fn taken(self) -> bool {
        matches!(self, Probe::Mapped | Probe::NotInFile)
    }

    fn detail(self) -> String {
        match self {
            Probe::Refused(code) => format!("refused ({code})"),
            other => other.name().to_owned(),
        }
    }
}

/// Why Test C wasn't run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotRun {
    /// The camera took Test A's probe, so there was nothing for Test C to settle.
    ProbeTaken,
    /// The sweep was skipped before Test A's probe.
    NoProbe,
    /// The map doesn't write the live film simulation.
    HeldBack(HeldBack),
    /// The live film simulation already read as ACROS, so Test C would repeat Test A.
    AlreadyHeld,
    /// The live film simulation no longer read as it did before the map.
    Drifted,
    /// The camera didn't take the live film simulation the test sets.
    LiveNotTaken,
}

impl NotRun {
    pub fn reason(self) -> &'static str {
        match self {
            NotRun::ProbeTaken => "Test A's probe was taken",
            NotRun::NoProbe => "the sweep was skipped before Test A's probe",
            NotRun::HeldBack(held_back) => held_back.reason(),
            NotRun::AlreadyHeld => "the live film simulation already read as ACROS, so the test would repeat Test A",
            NotRun::Drifted => "the live film simulation no longer read as it did before the map",
            NotRun::LiveNotTaken => "the camera didn't take the live film simulation the test sets",
        }
    }
}

/// Test C: Test A with the live film simulation set to ACROS as well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WithLive {
    NotRun(NotRun),
    Ran(Probe),
}

/// Test B: Test A after a new session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionTest {
    /// This tool opens a new session before every download, so Tests A and C already follow one.
    PartOfEveryTest,
    /// The driver owns the session, as under WPD.
    Skipped,
}

impl SessionTest {
    pub fn name(self) -> &'static str {
        match self {
            SessionTest::PartOfEveryTest => "part of every test",
            SessionTest::Skipped => "skipped",
        }
    }

    pub fn reason(self) -> &'static str {
        match self {
            SessionTest::PartOfEveryTest => "this tool opens a new session before every download",
            SessionTest::Skipped => "the driver owns the session, so this tool can't open a new one",
        }
    }
}

/// What the tests of one axis say about the live film simulation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finding {
    /// Test A mapped the axis.
    OverrideUnnecessary,
    /// The camera refused Test A's probe and Test C mapped the axis.
    SupportsOverride,
    /// The camera refused both probes.
    Unresolved,
    /// The tests don't tell, for `Axis::inconclusive_because`.
    Inconclusive,
}

/// One axis's tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Axis {
    pub code: u16,
    /// `settings_mapper.py`'s name for the axis.
    pub key: &'static str,
    /// Test A's probe; None when the sweep was skipped before it.
    pub bank_only: Option<Probe>,
    pub session: SessionTest,
    pub with_live: WithLive,
}

impl Axis {
    pub fn finding(&self) -> Finding {
        match (self.bank_only, self.with_live) {
            (Some(Probe::Mapped), _) => Finding::OverrideUnnecessary,
            (Some(Probe::NotInFile) | None, _) => Finding::Inconclusive,
            (_, WithLive::Ran(Probe::Mapped)) => Finding::SupportsOverride,
            (_, WithLive::Ran(Probe::NotInFile) | WithLive::NotRun(_)) => Finding::Inconclusive,
            (_, WithLive::Ran(Probe::NotReadBack | Probe::Refused(_))) => Finding::Unresolved,
        }
    }

    /// Whether either test went on to the axis's sweep.
    pub fn swept(&self) -> bool {
        self.bank_only.is_some_and(Probe::taken) || matches!(self.with_live, WithLive::Ran(probe) if probe.taken())
    }

    /// The finding in words, as `steps.json` records it and the operator reads it.
    pub fn finding_text(&self) -> String {
        match self.finding() {
            Finding::OverrideUnnecessary => {
                "an explicit 0xD001 override was unnecessary under these conditions".to_owned()
            }
            Finding::SupportsOverride => "evidence supporting the override, pending repeatability".to_owned(),
            Finding::Unresolved => "the cause remains unresolved".to_owned(),
            Finding::Inconclusive => format!("inconclusive: {}", self.inconclusive_because()),
        }
    }

    fn inconclusive_because(&self) -> &'static str {
        const NOT_IN_FILE: &str = "the camera took the probe and the settings file showed no change with it";
        match (self.bank_only, self.with_live) {
            (None, _) => NotRun::NoProbe.reason(),
            (Some(Probe::NotInFile), _) | (_, WithLive::Ran(Probe::NotInFile)) => NOT_IN_FILE,
            (_, WithLive::NotRun(not_run)) => not_run.reason(),
            (_, WithLive::Ran(_)) => "",
        }
    }

    /// Why the axis wasn't swept, for its skip step: each test's answer.
    pub fn skip_reason(&self) -> String {
        let bank_only = self.bank_only.map_or("no probe".to_owned(), Probe::detail);
        match self.with_live {
            WithLive::Ran(probe) => format!("Test A: {bank_only}; Test C: {}", probe.detail()),
            WithLive::NotRun(not_run) => format!("Test A: {bank_only}; Test C not run: {}", not_run.reason()),
        }
    }

    /// The tests as `steps.json` records them.
    pub fn record(&self) -> Value {
        let (with_live, reason) = match self.with_live {
            WithLive::Ran(probe) => (probe.name(), None),
            WithLive::NotRun(not_run) => ("not run", Some(not_run.reason())),
        };
        json!({
            "property": code_name(self.code), "key": self.key,
            "A": self.bank_only.map_or("no probe", Probe::name),
            "B": self.session.name(), "B_reason": self.session.reason(),
            "C": with_live, "C_reason": reason,
            "finding": self.finding_text(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REFUSED: Probe = Probe::Refused(ResponseCode::INVALID_DEVICE_PROP_VALUE);

    fn axis(bank_only: Option<Probe>, with_live: WithLive) -> Axis {
        Axis { code: 0xD193, key: "mono_wc", bank_only, session: SessionTest::Skipped, with_live }
    }

    #[test]
    fn reads_the_tests_no_further_than_they_go() {
        let not_needed = WithLive::NotRun(NotRun::ProbeTaken);
        let cases = [
            (axis(Some(Probe::Mapped), not_needed), Finding::OverrideUnnecessary),
            (axis(Some(REFUSED), WithLive::Ran(Probe::Mapped)), Finding::SupportsOverride),
            (axis(Some(Probe::NotReadBack), WithLive::Ran(Probe::Mapped)), Finding::SupportsOverride),
            (axis(Some(REFUSED), WithLive::Ran(REFUSED)), Finding::Unresolved),
            (axis(Some(REFUSED), WithLive::NotRun(NotRun::Drifted)), Finding::Inconclusive),
            (axis(Some(REFUSED), WithLive::Ran(Probe::NotInFile)), Finding::Inconclusive),
            (axis(Some(Probe::NotInFile), not_needed), Finding::Inconclusive),
            (axis(None, WithLive::NotRun(NotRun::NoProbe)), Finding::Inconclusive),
        ];
        for (axis, finding) in cases {
            assert_eq!(axis.finding(), finding, "{axis:?}");
        }
    }

    #[test]
    fn says_why_a_test_was_inconclusive() {
        let held_back = axis(Some(REFUSED), WithLive::NotRun(NotRun::HeldBack(HeldBack::AutoUpdateNotOff)));
        assert_eq!(held_back.finding_text(), "inconclusive: AUTO UPDATE CUSTOM SETTING isn't reported off");
        assert_eq!(
            held_back.skip_reason(),
            "Test A: refused (0x201C Invalid DeviceProp Value); Test C not run: AUTO UPDATE CUSTOM SETTING isn't reported off"
        );
    }
}
