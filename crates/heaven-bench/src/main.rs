//! ```text
//! heaven-bench show --case <name> | --played <file> --out <folder>
//!                   [--from s] [--until s] [--every n] [--film] [--heat] [--grasp n]... [--save <file>]
//! heaven-bench gate [--case <name>] [--write] [--all]
//! ```

#![forbid(unsafe_code)]

use std::{path::PathBuf, process::ExitCode, str::FromStr};

use anyhow::{Context, Result, bail};
use heaven_bench::{
    case::{self, Case},
    gate,
    show::{Wanted, show},
};

const HELP: &str =
    "heaven-bench show --case <name>|--played <file> --out <folder> [--from s] [--until s] [--every n] [--film] [--heat] [--grasp n] [--save file]
heaven-bench gate [--case <name>] [--write] [--all]";

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(why) => {
            eprintln!("{why:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Vec<String>) -> Result<bool> {
    let mut args = args.into_iter();
    let what = args.next();
    let mut args = args.peekable();
    let mut wanted = Wanted::default();
    let (mut name, mut file, mut save, mut write, mut all) = (None, None, None, false, false);
    fn next<T: FromStr>(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<T>
    where
        T::Err: std::error::Error + Send + Sync + 'static,
    {
        args.next().with_context(|| format!("{flag} needs something behind it"))?.parse().with_context(|| format!("what stands behind {flag}"))
    }
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--case" => name = Some(next::<String>(&mut args, &flag)?),
            "--write" if what.as_deref() == Some("gate") => write = true,
            "--all" if what.as_deref() == Some("gate") => all = true,
            _ if what.as_deref() != Some("show") => bail!("{flag} is nothing that this knows\n{HELP}"),
            "--played" => file = Some(next::<PathBuf>(&mut args, &flag)?),
            "--out" => wanted.out = next(&mut args, &flag)?,
            "--from" => wanted.from = next(&mut args, &flag)?,
            "--until" => wanted.until = Some(next(&mut args, &flag)?),
            "--every" => wanted.every = Some(next(&mut args, &flag)?),
            "--film" => wanted.film = true,
            "--heat" => wanted.heat = true,
            "--grasp" => wanted.grasps.push(next(&mut args, &flag)?),
            "--save" => save = Some(next::<PathBuf>(&mut args, &flag)?),
            _ => bail!("{flag} is nothing that this knows\n{HELP}"),
        }
    }
    match what.as_deref() {
        Some("gate") => gate::run_with(name.as_deref(), write, all),
        Some("show") => {
            let case = match (name, file) {
                (Some(name), None) => Case::open(&name)?,
                (None, Some(file)) => Case::read(&file)?,
                _ => bail!("say one thing to show: --case {} or --played <file>", case::names()?.join("|")),
            };
            if let Some(path) = save {
                case.save(&path)?;
            }
            show(&case, &wanted)?;
            Ok(true)
        }
        _ => {
            println!("{HELP}");
            Ok(what.is_none())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_only_flags_are_rejected_by_show() {
        for flag in ["--all", "--write"] {
            let err = run(vec!["show".into(), flag.into()]).unwrap_err().to_string();
            assert!(err.contains(flag), "expected {flag} in error: {err}");
        }
    }
}
