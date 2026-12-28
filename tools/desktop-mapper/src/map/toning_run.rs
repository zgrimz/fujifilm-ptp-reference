//! Runs a map's Monochromatic Color sweeps as the tests [`crate::toning`] describes.

use serde_json::{Value, json};

use super::{MapStop, Session, extend, write_row};
use crate::bank::{self, Changes, code_name};
use crate::camera::WriteAnswer;
use crate::plan::Sweep;
use crate::toning::{Axis, NotRun, Probe, SessionTest, WithLive};

/// One menu step of Monochromatic Color on the wire (record `docs/03-encodings.md`).
const STEP: i16 = 10;
const MAGENTA_GREEN: u16 = 0xD194;

/// Which of an axis's tests is running.
#[derive(Clone, Copy)]
enum Test {
    /// Test A.
    BankOnly,
    /// Test C, with the live film simulation to set.
    WithLive(u16),
}

impl Test {
    fn letter(self) -> &'static str {
        match self {
            Test::BankOnly => "A",
            Test::WithLive(_) => "C",
        }
    }

    fn live(self) -> Option<u16> {
        match self {
            Test::BankOnly => None,
            Test::WithLive(simulation) => Some(simulation),
        }
    }
}

/// How far one test got.
enum Attempt {
    Probed(Probe),
    /// The sweep was skipped before its probe, with the skip recorded.
    NoProbe,
    /// The camera didn't take, or didn't keep, the live film simulation the test sets.
    LiveNotTaken,
}

/// A download with its bytes as the camera gave them.
struct Kept {
    id: usize,
    bytes: Vec<u8>,
}

/// The value a probe writes: one step up on warm–cool and one down on magenta–green, or the other
/// way when the axis already holds that.
fn probe_value(code: u16, held: u16) -> u16 {
    let step = if code == MAGENTA_GREEN { -STEP } else { STEP } as u16;
    if held == step { step.wrapping_neg() } else { step }
}

/// How many bytes differ between `reference` and `probed` and read in `restored` as in
/// `reference`. The bytes a camera changes by itself between downloads rarely do both.
fn changed_and_back(reference: &[u8], probed: &[u8], restored: &[u8]) -> usize {
    reference
        .iter()
        .zip(probed)
        .zip(restored)
        .filter(|((before, with), after)| before != with && before == after)
        .count()
}

impl Session<'_> {
    /// Runs `sweep` as Test A and, when the camera refuses that probe and the map may write the
    /// live film simulation, as Test C with it set to `live`. Each test puts the bank back, and
    /// the live film simulation is put back before the next sweep.
    pub(super) fn run_toning(&mut self, sweep: &Sweep, live: u16) -> Result<(), MapStop> {
        let bank_only = match self.attempt(sweep, Test::BankOnly)? {
            Attempt::Probed(probe) => Some(probe),
            Attempt::NoProbe | Attempt::LiveNotTaken => None,
        };
        let with_live = match bank_only {
            None => WithLive::NotRun(NotRun::NoProbe),
            Some(probe) if probe.taken() => WithLive::NotRun(NotRun::ProbeTaken),
            Some(_) => match self.keeps_from_test_c(sweep, live)? {
                Some(not_run) => WithLive::NotRun(not_run),
                None => match self.attempt(sweep, Test::WithLive(live))? {
                    Attempt::Probed(probe) => WithLive::Ran(probe),
                    Attempt::NoProbe => WithLive::NotRun(NotRun::NoProbe),
                    Attempt::LiveNotTaken => WithLive::NotRun(NotRun::LiveNotTaken),
                },
            },
        };
        self.put_live_back()?;
        let session = match self.camera.camera.transport_kind().opens_sessions() {
            true => SessionTest::PartOfEveryTest,
            false => SessionTest::Skipped,
        };
        let axis = Axis { code: sweep.code, key: sweep.key, bank_only, session, with_live };
        if bank_only.is_some() && !axis.swept() {
            self.skip(sweep, axis.skip_reason(), None);
        }
        let mut step = json!({"kind": "toning_tests"});
        extend(&mut step, axis.record());
        self.steps.add(step);
        self.toning.push(axis);
        Ok(())
    }

    /// One test, with the bank put back and checked after it.
    fn attempt(&mut self, sweep: &Sweep, test: Test) -> Result<Attempt, MapStop> {
        let mut attempt = Attempt::NoProbe;
        self.with_restored_bank(self.request.bank, |session, changes| {
            attempt = session.probe_then_sweep(sweep, test, changes)?;
            Ok(())
        })?;
        Ok(attempt)
    }

    fn probe_then_sweep(&mut self, sweep: &Sweep, test: Test, changes: &mut Changes) -> Result<Attempt, MapStop> {
        let Some(ready) = self.prepare_sweep(sweep, changes)? else { return Ok(Attempt::NoProbe) };
        if !self.live_for(sweep, test, "before the reference download")? {
            return Ok(Attempt::LiveNotTaken);
        }
        let reference = self.download_kept(format!("reference {}", sweep.key))?;
        if !self.live_for(sweep, test, "after the reference download")? {
            return Ok(Attempt::LiveNotTaken);
        }
        self.steps.add(json!({
            "kind": "reference", "property": code_name(sweep.code), "key": sweep.key, "test": test.letter(),
            "wire": bank::as_u16(&ready.original), "file": reference.id, "preconditions": ready.preconditions,
        }));
        let held = bank::as_u16(&ready.original).expect("prepare_sweep reads two bytes");
        let Some((probe, last)) = self.probe(sweep, test, held, &reference)? else {
            return Ok(Attempt::LiveNotTaken);
        };
        if probe.taken() {
            self.sweep_values(sweep, last, test.live())?;
        }
        Ok(Attempt::Probed(probe))
    }

    /// Writes one step to the axis, reads it back, and when the camera took it downloads the
    /// file, puts back what the axis held and downloads again. The probe and the download the
    /// sweep goes on from; None when a download cost the test its live film simulation.
    fn probe(
        &mut self,
        sweep: &Sweep,
        test: Test,
        held: u16,
        reference: &Kept,
    ) -> Result<Option<(Probe, usize)>, MapStop> {
        self.check_for_stop()?;
        let value = probe_value(sweep.code, held);
        let check = self.camera.write_and_check(sweep.code, value)?;
        let mut step = json!({
            "kind": "probe", "test": test.letter(), "property": code_name(sweep.code), "key": sweep.key,
            "wire": value, "prev_file": reference.id,
        });
        extend(&mut step, write_row(&check, sweep.code, value));
        let WriteAnswer::Refused(code) = check.answer else {
            let probed = self.download_kept(format!("probe {}", sweep.key))?;
            let kept_live = self.live_for(sweep, test, "after the probe's download")?;
            let restore = self.camera.write_and_check(sweep.code, held)?;
            let mut restored = json!({"wire": held, "file": null});
            extend(&mut restored, write_row(&restore, sweep.code, held));
            let mut back = 0;
            let mut last = probed.id;
            if restore.answer == WriteAnswer::Accepted {
                let after = self.download_kept(format!("probe {} put back", sweep.key))?;
                back = changed_and_back(&reference.bytes, &probed.bytes, &after.bytes);
                restored["file"] = after.id.into();
                last = after.id;
            }
            let probe = match (check.ok(sweep.code, value), back) {
                (false, _) => Probe::NotReadBack,
                (true, 0) => Probe::NotInFile,
                (true, _) => Probe::Mapped,
            };
            extend(
                &mut step,
                json!({
                    "file": probed.id, "restored": restored, "bytes_changed_and_back": back, "result": probe.name(),
                }),
            );
            self.steps.add(step);
            let kept_live = kept_live && self.live_for(sweep, test, "after the probe was put back")?;
            return Ok(kept_live.then_some((probe, last)));
        };
        let probe = Probe::Refused(code);
        extend(&mut step, json!({"file": null, "restored": null, "result": probe.name()}));
        self.steps.add(step);
        Ok(Some((probe, reference.id)))
    }

    /// Test A records the live film simulation as it reads; Test C sets it. False when the camera
    /// didn't take what Test C sets.
    fn live_for(&mut self, sweep: &Sweep, test: Test, at: &str) -> Result<bool, MapStop> {
        let Test::WithLive(wanted) = test else {
            let (step, _) = self.live.note(&mut self.camera, at)?;
            self.add_live_step(step, sweep, test);
            return Ok(true);
        };
        let established = self.live.establish(&mut self.camera, wanted, at)?;
        self.add_live_step(established.step, sweep, test);
        Ok(established.ok)
    }

    fn add_live_step(&mut self, mut step: Value, sweep: &Sweep, test: Test) {
        extend(&mut step, json!({"key": sweep.key, "test": test.letter()}));
        self.steps.add(step);
    }

    /// Why Test C isn't run, when it isn't. The live film simulation is read first, before
    /// anything puts it back: a value the camera changed during Test A is a condition the test
    /// wasn't planned under.
    fn keeps_from_test_c(&mut self, sweep: &Sweep, live: u16) -> Result<Option<NotRun>, MapStop> {
        if let Some(held_back) = self.live.held_back() {
            return Ok(Some(NotRun::HeldBack(held_back)));
        }
        let (step, now) = self.live.note(&mut self.camera, "before Test C")?;
        self.add_live_step(step, sweep, Test::WithLive(live));
        Ok(if now != self.live.before() {
            Some(NotRun::Drifted)
        } else if now == Some(live) {
            Some(NotRun::AlreadyHeld)
        } else {
            None
        })
    }

    /// Puts the live film simulation back when it doesn't read as before the map, whether a test
    /// wrote it or the camera changed it, so that the next sweep starts from the same state. A map
    /// that may not write it leaves it for the map's end, which reports it.
    fn put_live_back(&mut self) -> Result<(), MapStop> {
        if self.live.held_back().is_some() {
            return Ok(());
        }
        let settled = self.live.settle(&mut self.camera);
        self.live_checked(settled)
    }

    fn download_kept(&mut self, purpose: String) -> Result<Kept, MapStop> {
        let (id, bytes) = self.download_bytes(purpose, true)?;
        Ok(Kept { id, bytes })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probes_one_step_from_what_the_axis_holds() {
        const WARM_COOL: u16 = 0xD193;
        assert_eq!(probe_value(WARM_COOL, 0), 10);
        assert_eq!(probe_value(WARM_COOL, 10), -10i16 as u16);
        assert_eq!(probe_value(MAGENTA_GREEN, 0), -10i16 as u16);
        assert_eq!(probe_value(MAGENTA_GREEN, -10i16 as u16), 10);
    }

    #[test]
    fn counts_only_bytes_that_changed_with_the_probe_and_went_back() {
        let reference = [1, 2, 3, 4];
        // The second byte changed and went back, the third changed and stayed, the fourth changed
        // by itself after the probe.
        assert_eq!(changed_and_back(&reference, &[1, 9, 9, 4], &[1, 2, 9, 7]), 1);
        assert_eq!(changed_and_back(&reference, &reference, &reference), 0);
    }
}
