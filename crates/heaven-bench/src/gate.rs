//! Whether the engine got worse. Every scene is worked out and measured, and held against the numbers in `benchmarks/handling.json`.
//!
//! That list only ever gets stricter by itself. To loosen a number or a limit somebody has to edit the file, and everybody sees that.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use anyhow::{Context, Result, bail, ensure};
use heaven_anim::handling::{HandlingLimits, METRICS, Metric};
use serde::{Deserialize, Serialize};

use crate::case::Case;

/// This share worse than what is written, and also more than a small step of its unit, is worse.
const WORSE: f32 = 0.10;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Benchmarks {
    pub about: String,
    pub cases: BTreeMap<String, Written>,
}

/// What is known about one scene.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Written {
    /// Why it does not work yet. Its numbers may be beyond their limits then, but only those that already were, and no further. It has to go
    /// from here as soon as it works. A scene that cannot be worked out at all has no numbers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fails: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub numbers: BTreeMap<String, Number>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Number {
    pub value: f32,
    /// Nothing for a number that nobody has a limit for yet. That one may still not get worse. The limit of the engine holds as well, so one
    /// that is written here can only be stricter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f32>,
}

/// The numbers of a scene that was worked out, or why there are none.
pub type Found = Result<BTreeMap<String, f32>, String>;

/// Numbers about whole bodies, out of [`heaven_anim::Report`]: the worst of everybody in a scene. Nobody has limits for them here, because
/// `heaven_clip::studio` grades a body.
const BODY: [(&str, &str); 7] = [
    ("feet_slide", "mm"),
    ("feet_below", "mm"),
    ("body_joints", "degrees"),
    ("body_jump", "cm"),
    ("ghost_force", "N"),
    ("ghost_torque", "Nm"),
    ("out_of_balance", "mm"),
];
/// How often the solver itself said that something could not be done.
const MISSED: &str = "missed";

/// The unit of a number, and how much of it nobody sees.
fn unit(name: &str) -> (&'static str, f32) {
    let unit = Metric::find(name).map(|it| it.unit).or_else(|| BODY.iter().find(|it| it.0 == name).map(|it| it.1)).unwrap_or("");
    let step = match unit {
        "mm" => 0.1,
        "degrees" => 0.5,
        "s" => 0.02,
        "peaks" => 0.5,
        "cm" => 0.2,
        "N" | "Nm" => 5.0,
        "m/s3" => 20.0,
        _ => 0.01,
    };
    (unit, step)
}

pub fn limit(name: &str) -> Option<f32> {
    if name == MISSED { Some(0.0) } else { Metric::find(name)?.limit(&HandlingLimits::default()) }
}

/// The stricter of what is written and what the engine says.
fn strictest(name: &str, written: Option<&Number>) -> Option<f32> {
    match (written.and_then(|it| it.limit), limit(name)) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Every number of a case.
pub fn numbers(case: &Case) -> Result<BTreeMap<String, f32>> {
    Ok(numbers_and_faults(case)?.0)
}

/// The same with who, when and where for everything that is beyond a limit.
fn numbers_and_faults(case: &Case) -> Result<(BTreeMap<String, f32>, Vec<String>)> {
    let (report, _) = case.measure()?;
    let faults = report.faults(&HandlingLimits::default()).iter().map(ToString::to_string).collect();
    // A draft keeps what the solver missed, and after that what the engine measured on it.
    let measured = case.played.measure().faults(&HandlingLimits::default()).len();
    let mut out: BTreeMap<String, f32> = METRICS.iter().map(|it| (it.name.into(), it.of(&report).worst)).collect();
    // In ground that gives way a foot stands under where that lay, and `in_print` says whether it is too deep.
    let soft = 1000.0 * case.gives()?.map_or(0.0, |it| it.loose);
    for person in &case.played.people {
        let it = &person.report;
        ensure!(it.below.is_finite(), "how deep {} stands is no number", person.name);
        let below = if it.below <= soft { 0.0 } else { it.below - soft };
        for ((name, _), value) in BODY.iter().zip([it.slide[1], below, it.beyond.0, it.jump.0, it.ghost_force[1], it.ghost_torque, it.zmp_out]) {
            ensure!(value.is_finite(), "{name} of {} is no number", person.name);
            let most = out.entry((*name).into()).or_insert(0.0);
            *most = most.max(value);
        }
    }
    out.insert(MISSED.into(), case.played.faults.len().saturating_sub(measured) as f32);
    if let Some((name, _)) = out.iter().find(|it| !it.1.is_finite()) {
        bail!("{name} is no number");
    }
    Ok((out, faults))
}

pub fn path() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../benchmarks/handling.json")
}

/// One line of the table.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub case: String,
    pub number: String,
    pub value: Option<f32>,
    pub written: Option<Number>,
    pub says: Says,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Says {
    Fine,
    Better,
    /// It is not in the file yet.
    New,
    Worse,
    Beyond,
    /// Known not to work, and it does not.
    Known(String),
    /// Known not to work, and now it does.
    Works,
    /// Nobody knew that it does not work.
    Broken(String),
    /// It is in the file, and nobody measured it.
    Missing,
}

impl Says {
    pub fn is_fine(&self) -> bool {
        matches!(self, Self::Fine | Self::Better | Self::Known(_))
    }
}

impl std::fmt::Display for Says {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Fine => out.write_str("ok"),
            Self::Better => out.write_str("better"),
            Self::New => out.write_str("NEW: write it with --write"),
            Self::Worse => out.write_str("WORSE"),
            Self::Beyond => out.write_str("BEYOND ITS LIMIT"),
            Self::Known(why) => write!(out, "known: {why}"),
            Self::Works => out.write_str("WORKS NOW: take it off the list with --write"),
            Self::Broken(why) => write!(out, "BROKEN: {why}"),
            Self::Missing => out.write_str("MISSING: nobody measured it"),
        }
    }
}

fn is_worse(name: &str, value: f32, before: f32) -> bool {
    value > before + (before.abs() * WORSE).max(unit(name).1)
}

/// Whether any of its numbers is beyond a limit, or no number at all.
fn is_beyond(found: &BTreeMap<String, f32>, written: &Written) -> bool {
    found.iter().any(|(name, value)| !value.is_finite() || strictest(name, written.numbers.get(name)).is_some_and(|limit| *value > limit))
}

/// Holds what was measured against what is written. `all` says that nobody left a scene out, so one that is written and not found is missing.
pub fn compare(found: &BTreeMap<String, Found>, benchmarks: &Benchmarks, all: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    for (case, found) in found {
        let mut row = |number: &str, value: Option<f32>, written: Option<Number>, says: Says| {
            rows.push(Row { case: case.clone(), number: number.into(), value, written, says });
        };
        let nothing = Written::default();
        let written = benchmarks.cases.get(case).unwrap_or(&nothing);
        let found = match (found, &written.fails) {
            (Ok(found), _) => found,
            (Err(_), Some(why)) if written.numbers.is_empty() => {
                row("", None, None, Says::Known(why.clone()));
                continue;
            }
            (Err(why), _) => {
                row("", None, None, Says::Broken(why.clone()));
                continue;
            }
        };
        if written.fails.is_some() && !is_beyond(found, written) {
            row("", None, None, Says::Works);
        }
        for (name, value) in found {
            let before = written.numbers.get(name).copied();
            let limit = strictest(name, before.as_ref());
            let too_much = |value: f32| limit.is_some_and(|limit| value > limit);
            let says = match (before, &written.fails) {
                _ if !value.is_finite() => Says::Broken("it is no number".into()),
                (Some(it), Some(why)) if too_much(*value) && too_much(it.value) && !is_worse(name, *value, it.value) => Says::Known(why.clone()),
                _ if too_much(*value) => Says::Beyond,
                (None, _) => Says::New,
                (Some(it), _) if is_worse(name, *value, it.value) => Says::Worse,
                (Some(it), _) if it.value - value > unit(name).1 => Says::Better,
                (Some(_), _) => Says::Fine,
            };
            row(name, Some(*value), Some(Number { value: before.map_or(f32::NAN, |it| it.value), limit }), says);
        }
        for (name, it) in written.numbers.iter().filter(|it| !found.contains_key(it.0)) {
            row(name, None, Some(*it), Says::Missing);
        }
    }
    for case in benchmarks.cases.keys().filter(|it| all && !found.contains_key(*it)) {
        rows.push(Row { case: case.clone(), number: String::new(), value: None, written: None, says: Says::Missing });
    }
    rows
}

/// Writes down what is better or new, and nothing else. A number that got worse stays as it was, and limits only get stricter.
pub fn tighten(found: &BTreeMap<String, Found>, benchmarks: &mut Benchmarks) {
    for (case, found) in found {
        let Ok(found) = found else { continue };
        let nothing = Written::default();
        let written = benchmarks.cases.get(case).unwrap_or(&nothing);
        let beyond = is_beyond(found, written);
        // What does not work has to be listed by hand, with a reason.
        if found.values().any(|it| !it.is_finite()) || beyond && written.fails.is_none() {
            continue;
        }
        let written = benchmarks.cases.entry(case.clone()).or_default();
        if !beyond {
            written.fails = None;
        }
        // A case that already has numbers gets no new failure by itself.
        let old = written.fails.is_some() && !written.numbers.is_empty();
        for (name, value) in found {
            if old && !written.numbers.contains_key(name) && strictest(name, None).is_some_and(|limit| *value > limit) {
                continue;
            }
            // Rounded up, so that the same scene is never worse than itself.
            let value = (value * 1000.0).ceil() / 1000.0;
            let number = written.numbers.entry(name.clone()).or_insert(Number { value, limit: None });
            *number = Number { value: number.value.min(value), limit: strictest(name, Some(number)) };
        }
    }
}

pub fn table(rows: &[Row]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let digits = |it: Option<f32>| it.filter(|it| it.is_finite()).map_or_else(|| "-".to_owned(), |it| format!("{it:.2}"));
    let wide = rows.iter().map(|it| it.case.len()).max().unwrap_or(4).max(4);
    let _ = writeln!(out, "{:wide$}  {:16} {:>10} {:>10} {:>8}  {:8} ", "case", "number", "now", "written", "limit", "unit");
    for row in rows {
        let (written, limit) = (row.written.map(|it| it.value), row.written.and_then(|it| it.limit));
        let _ = writeln!(
            out,
            "{:wide$}  {:16} {:>10} {:>10} {:>8}  {:8} {}",
            row.case,
            row.number,
            digits(row.value),
            digits(written),
            digits(limit),
            unit(&row.number).0,
            row.says
        );
    }
    out
}

/// Concise gate report: shows only notable (failing, improved, known) rows unless `all` is true.
pub fn report(rows: &[Row], cases: usize, all: bool) -> String {
    let mut out = String::new();
    let bad = rows.iter().filter(|it| !it.says.is_fine()).count();
    if all {
        out.push_str(&table(rows));
        out.push('\n');
    } else {
        let notable: Vec<Row> = rows.iter().filter(|it| !matches!(it.says, Says::Fine)).cloned().collect();
        if !notable.is_empty() {
            out.push_str(&table(&notable));
            out.push('\n');
        }
    }
    let unit = if cases == 1 { "scene" } else { "scenes" };
    if bad == 0 {
        out.push_str(&format!("{cases} {unit}, {} checks: nothing got worse.", rows.len()));
    } else {
        out.push_str(&format!("{bad} of {} checks across {cases} {unit} are not as they should be.", rows.len()));
    }
    out
}

fn worker_count(tasks: usize) -> usize {
    let requested = std::env::var("HEAVEN_BENCH_JOBS").ok().and_then(|v| v.parse::<usize>().ok()).filter(|&n| n > 0);
    let default = std::thread::available_parallelism().map(usize::from).unwrap_or(4).clamp(1, 6);
    requested.unwrap_or(default).min(tasks.max(1))
}

/// Works every scene out, or only one, and says whether all is well.
pub fn run(only: Option<&str>, write: bool) -> Result<bool> {
    run_with(only, write, false)
}

/// Same as [`run`], printing every `ok` row as well when `all` is true (or when `only` selects one scene).
pub fn run_with(only: Option<&str>, write: bool, all: bool) -> Result<bool> {
    let names: Vec<String> = match only {
        Some(name) => vec![name.into()],
        None => crate::case::names()?,
    };
    let look = |name: &String| -> (String, Found) {
        let found = Case::open(name).and_then(|it| numbers_and_faults(&it));
        // Whoever asks for one scene wants to know where it goes wrong.
        if let (Some(_), Ok((_, faults))) = (only, &found) {
            faults.iter().for_each(|it| println!("  {it}"));
        }
        (name.clone(), found.map(|it| it.0).map_err(|why| format!("{why:#}")))
    };
    let next = AtomicUsize::new(0);
    let results = Mutex::new(BTreeMap::new());
    let workers = worker_count(names.len());
    std::thread::scope(|scope| {
        let (names, look, next, results) = (&names, &look, &next, &results);
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(move || {
                    loop {
                        let idx = next.fetch_add(1, Ordering::Relaxed);
                        let Some(name) = names.get(idx) else { break };
                        let entry = look(name);
                        results.lock().unwrap_or_else(|e| e.into_inner()).insert(entry.0, entry.1);
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap_or_else(|why| std::panic::resume_unwind(why));
        }
    });
    let found = results.into_inner().unwrap_or_else(|e| e.into_inner());
    let path = path();
    let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let mut benchmarks: Benchmarks = serde_json::from_str(&text).with_context(|| format!("reading {}", path.display()))?;
    if write {
        tighten(&found, &mut benchmarks);
        std::fs::write(&path, serde_json::to_string_pretty(&benchmarks)? + "\n")?;
    }
    let rows = compare(&found, &benchmarks, only.is_none());
    println!("{}", report(&rows, names.len(), all || only.is_some()));
    let bad = rows.iter().filter(|it| !it.says.is_fine()).count();
    Ok(bad == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(all: &[(&str, f32)]) -> Found {
        Ok(all.iter().map(|it| (it.0.to_owned(), it.1)).collect())
    }

    fn written(all: &[(&str, f32)]) -> Written {
        Written { fails: None, numbers: all.iter().map(|it| (it.0.to_owned(), Number { value: it.1, limit: limit(it.0) })).collect() }
    }

    fn says(found: Found, written: Written) -> Vec<Says> {
        let benchmarks = Benchmarks { about: String::new(), cases: BTreeMap::from([("one".to_owned(), written)]) };
        compare(&BTreeMap::from([("one".to_owned(), found)]), &benchmarks, true).into_iter().map(|it| it.says).collect()
    }

    #[test]
    fn a_number_that_got_worse_fails_and_a_little_does_not() {
        let before = || written(&[("pad_off", 1.0)]);
        assert_eq!(says(found(&[("pad_off", 1.0)]), before()), [Says::Fine]);
        assert_eq!(says(found(&[("pad_off", 1.09)]), before()), [Says::Fine], "9 % is nothing");
        assert_eq!(says(found(&[("pad_off", 1.12)]), before()), [Says::Worse]);
        assert_eq!(says(found(&[("pad_off", 0.5)]), before()), [Says::Better]);
        // Of something small 10 % is nothing that anybody sees.
        assert_eq!(says(found(&[("pad_off", 0.08)]), written(&[("pad_off", 0.02)])), [Says::Fine]);
        assert!(!Says::Worse.is_fine() && Says::Better.is_fine());
    }

    #[test]
    fn a_limit_holds_whatever_is_written() {
        assert_eq!(says(found(&[("pad_off", 2.05)]), written(&[("pad_off", 2.0)])), [Says::Beyond]);
        assert_eq!(says(found(&[("flight_jolt", 500.0)]), written(&[("flight_jolt", 490.0)])), [Says::Fine], "that one has no limit");
        assert_eq!(says(found(&[("flight_jolt", 600.0)]), written(&[("flight_jolt", 490.0)])), [Says::Worse]);
        // Somebody may write a stricter limit by hand, and never a looser one or none.
        let by_hand = |value: f32, limit: Option<f32>| {
            let mut it = written(&[("pad_off", value)]);
            it.numbers.get_mut("pad_off").unwrap().limit = limit;
            it
        };
        assert_eq!(says(found(&[("pad_off", 2.05)]), by_hand(2.0, Some(3.0))), [Says::Beyond]);
        assert_eq!(says(found(&[("pad_off", 5.0)]), by_hand(5.0, None)), [Says::Beyond]);
        assert_eq!(says(found(&[("pad_off", 1.05)]), by_hand(1.0, Some(1.0))), [Says::Beyond]);
        let mut old = Benchmarks { about: String::new(), cases: BTreeMap::from([("one".to_owned(), by_hand(1.0, Some(3.0)))]) };
        tighten(&BTreeMap::from([("one".to_owned(), found(&[("pad_off", 1.0)]))]), &mut old);
        assert_eq!(old.cases["one"].numbers["pad_off"].limit, Some(2.0));
    }

    #[test]
    fn a_known_failure_passes_until_it_works() {
        let known = |all: &[(&str, f32)]| Written { fails: Some("fingers miss".into()), ..written(all) };
        let same = Says::Known("fingers miss".into());
        assert_eq!(says(Err("no solver".into()), known(&[])), std::slice::from_ref(&same));
        assert_eq!(says(found(&[("pad_in", 0.0), ("pad_off", 9.0)]), known(&[("pad_in", 0.0), ("pad_off", 9.0)])), [Says::Fine, same]);
        assert_eq!(says(found(&[("pad_off", 1.0)]), known(&[("pad_off", 9.0)])), [Says::Works, Says::Better]);
        assert!(!Says::Works.is_fine());
        assert_eq!(says(Err("it fell apart".into()), written(&[("pad_off", 1.0)])), [Says::Broken("it fell apart".into())]);
    }

    #[test]
    fn a_known_failure_hides_no_other() {
        let known = || Written { fails: Some("fingers miss".into()), ..written(&[("body", 0.0), ("feet_slide", 1.0), ("pad_off", 9.0)]) };
        let all = |body: f32, slides: f32, off: f32| says(found(&[("body", body), ("feet_slide", slides), ("pad_off", off)]), known());
        assert_eq!(all(500.0, 1.0, 9.0)[0], Says::Beyond, "another number is beyond its limit");
        assert_eq!(all(0.0, 30.0, 9.0)[1], Says::Worse, "another number got worse");
        assert_eq!(all(0.0, 1.0, 12.0)[2], Says::Beyond, "the same one got worse");
        assert_eq!(all(500.0, 1.0, 0.0)[0], Says::Beyond, "that one works and another does not");
        assert_eq!(says(Err("it fell apart".into()), known()), [Says::Broken("it fell apart".into())], "it had numbers before");
        // What nobody wrote down for it yet has to be written.
        let empty = Written { fails: Some("fingers miss".into()), numbers: BTreeMap::new() };
        assert_eq!(says(found(&[("body", 0.0), ("pad_off", 9.0)]), empty), [Says::New, Says::Beyond]);
    }

    #[test]
    fn what_is_no_number_is_never_fine_and_never_written() {
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for before in [written(&[("feet_slide", 1.0)]), Written { fails: Some("fingers miss".into()), ..written(&[("feet_slide", 1.0)]) }] {
                assert!(says(found(&[("feet_slide", value)]), before.clone()).iter().all(|it| !it.is_fine()), "{value}");
                let mut benchmarks = Benchmarks { about: String::new(), cases: BTreeMap::from([("one".to_owned(), before.clone())]) };
                tighten(&BTreeMap::from([("one".to_owned(), found(&[("feet_slide", value)]))]), &mut benchmarks);
                assert_eq!(benchmarks.cases["one"], before);
            }
        }
    }

    #[test]
    fn a_scene_that_is_gone_is_seen_when_somebody_looks_at_all_of_them() {
        let benchmarks = Benchmarks { about: String::new(), cases: BTreeMap::from([("gone".to_owned(), written(&[("pad_off", 1.0)]))]) };
        assert_eq!(compare(&BTreeMap::new(), &benchmarks, true)[0].says, Says::Missing);
        assert!(compare(&BTreeMap::new(), &benchmarks, false).is_empty());
    }

    #[test]
    fn what_the_solver_missed_and_the_worst_ghost_are_numbers() {
        let mut case = Case::open("step_in").unwrap();
        assert_eq!(numbers(&case).unwrap()["missed"], 0.0);
        case.played.faults.push("one at 1.200 s: a leg does not get there".into());
        case.played.people[0].report.ghost_force = [0.0, 500.0];
        case.played.people[0].report.ghost_torque = 200.0;
        let all = numbers(&case).unwrap();
        assert_eq!((all["missed"], all["ghost_force"], all["ghost_torque"]), (1.0, 500.0, 200.0));
        assert_eq!(limit("missed"), Some(0.0));
        case.played.people[0].report.below = f32::NAN;
        assert!(numbers(&case).is_err());
    }

    #[test]
    fn a_number_nobody_measures_any_more_and_a_new_one_are_seen() {
        assert_eq!(says(found(&[("pad_in", 0.5)]), written(&[("pad_off", 1.0)])), [Says::New, Says::Missing]);
        assert!(!Says::New.is_fine() && !Says::Missing.is_fine());
    }

    #[test]
    fn writing_only_makes_it_stricter() {
        let mut benchmarks = Benchmarks { about: String::new(), cases: BTreeMap::from([("one".to_owned(), written(&[("pad_off", 1.0), ("pad_in", 1.0)]))]) };
        let known = Written { fails: Some("it does not work".into()), numbers: BTreeMap::new() };
        benchmarks.cases.insert("known".into(), known.clone());
        benchmarks.cases.insert("still known".into(), known.clone());
        let all = BTreeMap::from([
            ("one".to_owned(), found(&[("pad_off", 1.5), ("pad_in", 0.4), ("through", 0.2)])),
            ("known".to_owned(), found(&[("pad_off", 0.3)])),
            ("still known".to_owned(), found(&[("pad_off", 8.0)])),
            ("bad and new".to_owned(), found(&[("pad_off", 8.0)])),
            ("broken".to_owned(), Err("it fell apart".into())),
        ]);
        tighten(&all, &mut benchmarks);
        let one = &benchmarks.cases["one"].numbers;
        assert_eq!((one["pad_off"].value, one["pad_in"].value, one["through"].value), (1.0, 0.4, 0.2));
        assert_eq!(one["through"].limit, Some(1.0));
        assert_eq!((benchmarks.cases["known"].fails.as_ref(), benchmarks.cases["known"].numbers["pad_off"].value), (None, 0.3));
        let still = &benchmarks.cases["still known"];
        assert_eq!((still.fails.as_deref(), still.numbers["pad_off"]), (Some("it does not work"), Number { value: 8.0, limit: Some(2.0) }));
        assert!(!benchmarks.cases.contains_key("bad and new") && !benchmarks.cases.contains_key("broken"));
        // What was just written is fine the next time, and what got worse is still worse.
        let rows = compare(&all, &benchmarks, true);
        let says = |case: &str, number: &str| rows.iter().find(|it| it.case == case && it.number == number).unwrap().says.clone();
        assert_eq!((says("one", "pad_in"), says("one", "pad_off")), (Says::Fine, Says::Worse));
    }

    #[test]
    fn concise_report_hides_ok_rows_and_keeps_notable_rows() {
        let benchmarks = Benchmarks { about: String::new(), cases: BTreeMap::from([("one".to_owned(), written(&[("pad_off", 1.0), ("pad_in", 1.0)]))]) };
        let ok_rows = compare(&BTreeMap::from([("one".to_owned(), found(&[("pad_off", 1.0), ("pad_in", 1.0)]))]), &benchmarks, true);
        let brief = report(&ok_rows, 1, false);
        assert_eq!(brief, "1 scene, 2 checks: nothing got worse.");
        let full = report(&ok_rows, 1, true);
        assert!(full.contains("pad_off") && full.contains("pad_in") && full.contains("nothing got worse."));

        let bad_rows = compare(&BTreeMap::from([("one".to_owned(), found(&[("pad_off", 1.5), ("pad_in", 1.0)]))]), &benchmarks, true);
        let concise_bad = report(&bad_rows, 1, false);
        assert!(concise_bad.contains("pad_off") && concise_bad.contains("WORSE"));
        assert!(!concise_bad.contains("pad_in"), "passing row should be omitted in concise output");
        assert!(concise_bad.contains("1 of 2 checks across 1 scene"));
    }
}
