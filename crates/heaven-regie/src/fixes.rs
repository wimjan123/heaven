//! Build fix discovery (hybrid Git trailers + story diff fallback + pasted fixes),
//! anchor resolution against a scene's `plan.json`, and local review-status persistence.

use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::model::{PlanSummary, timecode};

const STORE_VERSION: u32 = 1;
const GIT_LOG_LIMIT: &str = "200";
const GIT_DIFF_LIMIT: &str = "20";
/// Local review-status store file inside `Saved/Regie/`. Leading dot avoids colliding with any scene name.
pub const FIX_STORE_FILE: &str = ".seen_fixes.json";

/// Where a fix entry came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FixSource {
    /// Explicit `Regie-Fix:` line in a Git commit message.
    Trailer,
    /// Fallback inferred from a commit modifying `BuildData/Story/<Scene>/`.
    GitDiff,
    /// Imported directly from the clipboard via `Plak fixes`.
    Pasted,
}

impl FixSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Trailer => "Fix",
            Self::GitDiff => "Commit",
            Self::Pasted => "Geplakt",
        }
    }
}

/// Local review state stored per fix ID in `Saved/Regie/seen_fixes.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FixStatus {
    Accepted,
    Replied,
}

impl FixStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Accepted => "Akkoord",
            Self::Replied => "Gereageerd",
        }
    }
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

/// Target moment inside a scene, preferring beat+offset over raw frame numbers so
/// jumps stay accurate even when earlier timing shifts in a new build.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixAnchor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beat: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub offset: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timecode: Option<[u32; 3]>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
}

impl FixAnchor {
    /// Resolve this anchor to a concrete frame index in `plan`.
    pub fn resolve(&self, plan: &PlanSummary) -> u32 {
        let last = plan.frames.saturating_sub(1);
        if let Some(beat_id) = self.beat.as_deref()
            && let Some(beat) = plan.beats.iter().find(|b| b.id == beat_id).or_else(|| plan.beats.iter().find(|b| b.id.eq_ignore_ascii_case(beat_id)))
        {
            let max_in_beat = beat.end.saturating_sub(1).max(beat.start).min(last);
            return beat.start.saturating_add(self.offset).clamp(beat.start.min(last), max_in_beat);
        }
        if let Some(frame) = self.frame {
            return frame.min(last);
        }
        if let Some([minutes, seconds, picture]) = self.timecode {
            let fps = plan.fps.max(1);
            let total = minutes.saturating_mul(60).saturating_add(seconds).saturating_mul(fps).saturating_add(picture);
            return total.min(last);
        }
        0
    }

    pub fn display(&self, plan: Option<&PlanSummary>) -> String {
        if let Some(plan) = plan {
            let tc = timecode(self.resolve(plan), plan.fps);
            if let Some(beat) = &self.beat {
                return if self.offset > 0 { format!("{tc}  ·  {beat} +{}f", self.offset) } else { format!("{tc}  ·  {beat}") };
            }
            return tc;
        }
        if !self.label.is_empty() { self.label.clone() } else { "begin".into() }
    }
}

/// One fix entry surfaced in Regie's Fixes view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixEntry {
    pub id: String,
    pub scene: String,
    pub anchor: FixAnchor,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    pub source: FixSource,
}

impl FixEntry {
    pub fn short_commit(&self) -> Option<&str> {
        self.commit.as_deref().map(|sha| sha.get(..7).unwrap_or(sha))
    }

    pub fn short_date(&self) -> Option<String> {
        let raw = self.date.as_deref()?;
        // ISO-8601 `2026-12-30T14:22:00+01:00` -> `30-12 14:22`.
        match (raw.get(8..10), raw.get(5..7), raw.get(11..16)) {
            (Some(day), Some(month), Some(time)) => Some(format!("{day}-{month} {time}")),
            _ => Some(raw.to_string()),
        }
    }
}

/// Local review statuses + pasted fixes stored in `Saved/Regie/seen_fixes.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixStore {
    #[serde(default = "store_version")]
    pub version: u32,
    #[serde(default)]
    pub statuses: BTreeMap<String, FixStatus>,
    #[serde(default)]
    pub pasted: Vec<FixEntry>,
}

fn store_version() -> u32 {
    STORE_VERSION
}

impl Default for FixStore {
    fn default() -> Self {
        Self { version: STORE_VERSION, statuses: BTreeMap::new(), pasted: Vec::new() }
    }
}

pub fn read_fix_store(path: &Path) -> Result<FixStore> {
    if !path.exists() {
        return Ok(FixStore::default());
    }
    let text = fs::read_to_string(path).with_context(|| format!("could not read {}", path.display()))?;
    let store: FixStore = serde_json::from_str(&text).with_context(|| format!("invalid fix store in {}", path.display()))?;
    ensure!(store.version == STORE_VERSION, "Onbekend formaat in {}", path.display());
    Ok(store)
}

pub fn save_fix_store(path: &Path, store: &FixStore) -> Result<()> {
    let tmp = path.with_extension("tmp");
    let body = serde_json::to_string_pretty(store)? + "\n";
    fs::write(&tmp, body).with_context(|| format!("could not write {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("could not replace {}", path.display()))?;
    Ok(())
}

/// Parse an anchor string such as `door +14f`, `door +14f (beeld 120)`, `beeld 420`, `f420`, or `00:01:12`.
pub fn parse_anchor(raw: &str) -> FixAnchor {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return FixAnchor::default();
    }
    let mut out = FixAnchor { label: trimmed.to_string(), ..FixAnchor::default() };

    // Split off an optional parenthesized fallback such as `door +14f (beeld 120)`.
    let (main_part, paren_part) = match (trimmed.find('('), trimmed.rfind(')')) {
        (Some(open), Some(close)) if close > open => (trimmed[..open].trim(), Some(trimmed[open + 1..close].trim())),
        _ => (trimmed, None),
    };

    // If a range like `door +14f tot hall +2f` is given, anchor to its start.
    let start_part = split_range_start(main_part);
    fill_anchor_part(start_part, &mut out);
    if let Some(extra) = paren_part {
        fill_anchor_part(split_range_start(extra), &mut out);
    }
    out
}

fn split_range_start(text: &str) -> &str {
    for sep in [" tot ", " t/m ", " - ", " to "] {
        if let Some(idx) = text.to_ascii_lowercase().find(sep) {
            return text[..idx].trim();
        }
    }
    text.trim()
}

fn fill_anchor_part(part: &str, out: &mut FixAnchor) {
    let part = part.trim();
    if part.is_empty() {
        return;
    }
    // Timecode `MM:SS:FF`
    if let Some(tc) = parse_timecode(part) {
        out.timecode.get_or_insert(tc);
        return;
    }
    // Explicit frame forms: `beeld 120`, `frame 120`, `f120`, `#120`, or bare integer `120`.
    if let Some(frame) = parse_frame_number(part) {
        out.frame.get_or_insert(frame);
        return;
    }
    // `beat +14f` or `beat+14`
    if let Some(plus) = part.find('+') {
        let beat = part[..plus].trim();
        let off = part[plus + 1..].trim().trim_end_matches(['f', 'F']).trim();
        if is_beat_token(beat)
            && let Ok(offset) = off.parse::<u32>()
            && out.beat.is_none()
        {
            out.beat = Some(beat.to_string());
            out.offset = offset;
            return;
        }
    }
    // Plain beat identifier (`door`, `line_hello`, etc.).
    if is_beat_token(part) && out.beat.is_none() {
        out.beat = Some(part.to_string());
    }
}

fn parse_timecode(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split(':');
    let m = parts.next()?.parse::<u32>().ok()?;
    let s = parts.next()?.parse::<u32>().ok()?;
    let f = parts.next()?.parse::<u32>().ok()?;
    parts.next().is_none().then_some([m, s, f])
}

fn parse_frame_number(text: &str) -> Option<u32> {
    let lower = text.to_ascii_lowercase();
    for prefix in ["beeld ", "beelds ", "frame ", "frames "] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            return rest.trim().parse::<u32>().ok();
        }
    }
    if let Some(rest) = lower.strip_prefix('f').or_else(|| lower.strip_prefix('#'))
        && !rest.is_empty()
        && rest.chars().all(|c| c.is_ascii_digit())
    {
        return rest.parse::<u32>().ok();
    }
    if text.chars().all(|c| c.is_ascii_digit()) {
        return text.parse::<u32>().ok();
    }
    None
}

fn is_beat_token(text: &str) -> bool {
    !text.is_empty() && !text.chars().any(char::is_whitespace)
}

/// Strip an optional trailing `[note:<id>]`, `(note:<id>)`, `[notitie-id:<id>]`, or `note:<id>` token.
fn extract_note_id(text: &str) -> (String, Option<String>) {
    let trimmed = text.trim();
    for (open, close) in [('[', ']'), ('(', ')')] {
        if let Some(rest) = trimmed.strip_suffix(close)
            && let Some(idx) = rest.rfind(open)
        {
            let inner = rest[idx + 1..].trim();
            if let Some(id) = parse_note_tag(inner) {
                return (rest[..idx].trim().to_string(), Some(id));
            }
        }
    }
    if let Some((head, tail)) = trimmed.rsplit_once(char::is_whitespace)
        && let Some(id) = parse_note_tag(tail)
    {
        return (head.trim().to_string(), Some(id));
    }
    (trimmed.to_string(), None)
}

fn parse_note_tag(tag: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    for prefix in ["note:", "notitie:", "notitie-id:", "note_id:", "id:"] {
        if lower.starts_with(prefix) {
            let raw = tag.get(prefix.len()..)?.trim();
            if !raw.is_empty() && !raw.contains(char::is_whitespace) {
                return Some(raw.to_string());
            }
        }
    }
    None
}

fn stable_pasted_id(scene: &str, anchor: &str, summary: &str, note_id: Option<&str>) -> String {
    let mut hasher = Sha256::new();
    hasher.update(scene.as_bytes());
    hasher.update(b"\x1f");
    hasher.update(anchor.as_bytes());
    hasher.update(b"\x1f");
    hasher.update(summary.as_bytes());
    hasher.update(b"\x1f");
    if let Some(id) = note_id {
        hasher.update(id.as_bytes());
    }
    let digest = hasher.finalize();
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    format!("pasted:{hex}")
}

/// Parse one `Regie-Fix:` line.
/// Accepted formats:
/// - `Regie-Fix: <Scene> | <anchor> | <summary> [note:<id>]`
/// - `Regie-Fix: <Scene> | <summary> [note:<id>]`
pub fn parse_regie_fix_line(line: &str, commit: Option<&str>, date: Option<&str>, index: usize, source: FixSource) -> Option<FixEntry> {
    let mut s = line.trim();
    // Allow markdown bullets or quote prefixes when pasted from agent replies or PR bodies.
    while let Some(rest) = s.strip_prefix("- ").or_else(|| s.strip_prefix("* ")).or_else(|| s.strip_prefix("> ")) {
        s = rest.trim_start();
    }
    let prefix_len = "regie-fix:".len();
    let head = s.get(..prefix_len)?;
    if !head.eq_ignore_ascii_case("regie-fix:") {
        return None;
    }
    let payload = s[prefix_len..].trim();
    let parts: Vec<&str> = payload.splitn(3, '|').map(str::trim).collect();
    let (scene, anchor_raw, summary_raw) = match parts.as_slice() {
        [scene, anchor, summary] => (*scene, *anchor, *summary),
        [scene, summary] => (*scene, "", *summary),
        _ => return None,
    };
    if scene.is_empty() {
        return None;
    }
    let (summary, note_id) = extract_note_id(summary_raw);
    if summary.is_empty() {
        return None;
    }
    let anchor = parse_anchor(anchor_raw);
    let id = match commit {
        Some(sha) => format!("git:{sha}:{index}"),
        None => stable_pasted_id(scene, &anchor.label, &summary, note_id.as_deref()),
    };
    Some(FixEntry { id, scene: scene.to_string(), anchor, summary, note_id, commit: commit.map(ToOwned::to_owned), date: date.map(ToOwned::to_owned), source })
}

#[derive(Deserialize)]
struct JsonFixInput {
    #[serde(default)]
    scene: Option<String>,
    summary: String,
    #[serde(default)]
    anchor: Option<String>,
    #[serde(default)]
    beat: Option<String>,
    #[serde(default)]
    offset: Option<u32>,
    #[serde(default)]
    frame: Option<u32>,
    #[serde(default)]
    note_id: Option<String>,
    #[serde(default)]
    commit: Option<String>,
    #[serde(default)]
    date: Option<String>,
}

impl JsonFixInput {
    fn into_entry(self, default_scene: &str) -> Option<FixEntry> {
        let scene = self.scene.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(default_scene).to_string();
        let summary = self.summary.trim().to_string();
        if scene.is_empty() || summary.is_empty() {
            return None;
        }
        let mut anchor = self.anchor.as_deref().map(parse_anchor).unwrap_or_default();
        if let Some(beat) = self.beat.filter(|s| !s.trim().is_empty()) {
            anchor.beat = Some(beat.trim().to_string());
            if let Some(offset) = self.offset {
                anchor.offset = offset;
            }
        }
        if let Some(frame) = self.frame {
            anchor.frame = Some(frame);
        }
        if anchor.label.is_empty() {
            anchor.label = match (&anchor.beat, anchor.offset, anchor.frame) {
                (Some(b), 0, _) => b.clone(),
                (Some(b), off, _) => format!("{b} +{off}f"),
                (None, _, Some(f)) => format!("beeld {f}"),
                _ => String::new(),
            };
        }
        let note_id = self.note_id.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let id = stable_pasted_id(&scene, &anchor.label, &summary, note_id.as_deref());
        Some(FixEntry { id, scene, anchor, summary, note_id, commit: self.commit, date: self.date, source: FixSource::Pasted })
    }
}

/// Parse fixes pasted from the clipboard: supports `Regie-Fix:` lines and JSON objects/arrays.
pub fn parse_pasted_fixes(text: &str, default_scene: &str) -> Vec<FixEntry> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.starts_with('[')
        && let Ok(items) = serde_json::from_str::<Vec<JsonFixInput>>(trimmed)
    {
        return items.into_iter().filter_map(|item| item.into_entry(default_scene)).collect();
    }
    if trimmed.starts_with('{')
        && let Ok(item) = serde_json::from_str::<JsonFixInput>(trimmed)
    {
        return item.into_entry(default_scene).into_iter().collect();
    }
    let mut out = Vec::new();
    for (idx, line) in trimmed.lines().enumerate() {
        if let Some(entry) = parse_regie_fix_line(line, None, None, idx, FixSource::Pasted) {
            out.push(entry);
        }
    }
    out
}

/// Load fixes from Git history in `root`:
/// 1. Explicit `Regie-Fix:` lines across the latest commits (accurate anchor, summary, and optional `note_id`).
/// 2. Automatic fallback from commits that touched `BuildData/Story/<Scene>/montage.json` or `.yarn`
///    without an explicit `Regie-Fix:` trailer.
pub fn load_git_fixes(root: &Path, known_scenes: &[String]) -> Vec<FixEntry> {
    let Some(raw_log) = run_git(root, &["log", "-n", GIT_LOG_LIMIT, "--format=%H%x1f%cI%x1f%s%x1f%b%x1e"]) else {
        return Vec::new();
    };
    let mut commit_order: BTreeMap<String, usize> = BTreeMap::new();
    let mut trailer_commits: HashSet<String> = HashSet::new();
    let mut ordered_entries: Vec<(usize, FixEntry)> = Vec::new();

    for (order, record) in raw_log.split('\x1e').enumerate() {
        let record = record.trim();
        if record.is_empty() {
            continue;
        }
        let mut fields = record.splitn(4, '\x1f');
        let Some(sha) = fields.next().map(str::trim).filter(|s| !s.is_empty()) else { continue };
        let date = fields.next().map(str::trim).filter(|s| !s.is_empty());
        let subject = fields.next().unwrap_or("");
        let body = fields.next().unwrap_or("");
        commit_order.insert(sha.to_string(), order);

        let mut found = 0usize;
        for line in std::iter::once(subject).chain(body.lines()) {
            if let Some(entry) = parse_regie_fix_line(line, Some(sha), date, found, FixSource::Trailer) {
                if known_scenes.is_empty() || known_scenes.iter().any(|s| s == &entry.scene) {
                    ordered_entries.push((order, entry));
                }
                found += 1;
            }
        }
        if found > 0 {
            trailer_commits.insert(sha.to_string());
        }
    }

    // Fallback: inspect recent commits that modified `BuildData/Story/` without a `Regie-Fix:` trailer.
    if let Some(raw_diff) =
        run_git(root, &["log", "-n", GIT_DIFF_LIMIT, "-p", "-U0", "--format=%x1eCOMMIT%x1f%H%x1f%cI%x1f%s%x1f%b%x1f", "--", "BuildData/Story"])
    {
        let next_order = commit_order.len();
        for (fallback_idx, block) in raw_diff.split("\x1eCOMMIT\x1f").skip(1).enumerate() {
            let mut fields = block.splitn(5, '\x1f');
            let Some(sha) = fields.next().map(str::trim).filter(|s| !s.is_empty()) else { continue };
            if trailer_commits.contains(sha) {
                continue;
            }
            let date = fields.next().map(str::trim).filter(|s| !s.is_empty());
            let subject = fields.next().map(str::trim).unwrap_or("");
            let body = fields.next().unwrap_or("");
            let diff = fields.next().unwrap_or("");
            if subject.is_empty() {
                continue;
            }
            // Even if this story commit fell outside the general 200-commit window, never synthesize a fallback
            // for a commit that already carries explicit `Regie-Fix:` trailers.
            let mut extra_found = 0usize;
            for line in std::iter::once(subject).chain(body.lines()) {
                if let Some(entry) = parse_regie_fix_line(line, Some(sha), date, extra_found, FixSource::Trailer) {
                    if known_scenes.is_empty() || known_scenes.iter().any(|s| s == &entry.scene) {
                        let order = commit_order.get(sha).copied().unwrap_or(next_order + fallback_idx);
                        ordered_entries.push((order, entry));
                    }
                    extra_found += 1;
                }
            }
            if extra_found > 0 {
                trailer_commits.insert(sha.to_string());
                continue;
            }
            let order = commit_order.get(sha).copied().unwrap_or(next_order + fallback_idx);
            let scene_beats = extract_story_diff_scenes(diff);
            for (scene, beat) in scene_beats {
                if !known_scenes.is_empty() && !known_scenes.iter().any(|s| s == &scene) {
                    continue;
                }
                let anchor = match beat {
                    Some(b) => FixAnchor { beat: Some(b.clone()), label: b, ..FixAnchor::default() },
                    None => FixAnchor::default(),
                };
                ordered_entries.push((
                    order,
                    FixEntry {
                        id: format!("diff:{sha}:{scene}"),
                        scene,
                        anchor,
                        summary: subject.to_string(),
                        note_id: None,
                        commit: Some(sha.to_string()),
                        date: date.map(ToOwned::to_owned),
                        source: FixSource::GitDiff,
                    },
                ));
            }
        }
    }

    ordered_entries.sort_by_key(|(order, _)| *order);
    ordered_entries.into_iter().map(|(_, entry)| entry).collect()
}

fn run_git(root: &Path, args: &[&str]) -> Option<String> {
    let out =
        Command::new("git").arg("-c").arg("core.quotePath=false").arg("-C").arg(root).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Extract touched scenes and the first changed beat/line ID per scene from a `git log -p -U0` diff under `BuildData/Story/`.
/// Prefers added (`+`) lines over deleted (`-`) lines so renamed beats target the new identifier.
fn extract_story_diff_scenes(diff: &str) -> BTreeMap<String, Option<String>> {
    let mut scenes: BTreeMap<String, (Option<String>, Option<String>)> = BTreeMap::new();
    let mut current: Option<(String, bool)> = None; // (scene_name, is_yarn)

    for line in diff.lines() {
        if let Some(path) = line.strip_prefix("+++ b/").or_else(|| line.strip_prefix("--- a/")) {
            // Git appends a trailing tab to diff headers whose path contains spaces.
            let path = path.trim_end_matches('\t');
            if let Some(rest) = path.strip_prefix("BuildData/Story/") {
                let mut comps = rest.split('/');
                if let (Some(scene), Some(file)) = (comps.next(), comps.next())
                    && !scene.is_empty()
                    && (file == "montage.json" || file.ends_with(".yarn"))
                {
                    scenes.entry(scene.to_string()).or_insert((None, None));
                    current = Some((scene.to_string(), file.ends_with(".yarn")));
                    continue;
                }
            }
            if line.starts_with("+++ ") {
                current = None;
            }
            continue;
        }
        let Some((scene, is_yarn)) = current.as_ref() else { continue };
        let is_add = line.starts_with('+') && !line.starts_with("+++");
        let is_del = line.starts_with('-') && !line.starts_with("---");
        if !is_add && !is_del {
            continue;
        }
        let slot = scenes.entry(scene.clone()).or_insert((None, None));
        if is_add && slot.0.is_some() || is_del && slot.1.is_some() {
            continue;
        }
        let content = &line[1..];
        let detected = if *is_yarn { detect_yarn_beat(content) } else { detect_montage_beat(content) };
        if let Some(beat) = detected {
            if is_add {
                slot.0 = Some(beat);
            } else {
                slot.1 = Some(beat);
            }
        }
    }
    scenes.into_iter().map(|(scene, (added, deleted))| (scene, added.or(deleted))).collect()
}

fn detect_yarn_beat(line: &str) -> Option<String> {
    if let Some(idx) = line.find("#line:") {
        let rest = &line[idx + "#line:".len()..];
        let token: String = rest.chars().take_while(|c| !c.is_whitespace() && !matches!(c, '#' | '<' | '>' | '"' | '\'')).collect();
        if !token.is_empty() {
            return Some(token);
        }
    }
    // `<<cue door>>` or `<<do door ...>>`
    if let Some(start) = line.find("<<")
        && let Some(end) = line[start + 2..].find(">>")
    {
        let inner = line[start + 2..start + 2 + end].trim();
        let mut parts = inner.split_whitespace();
        let cmd = parts.next()?;
        if matches!(cmd, "cue" | "do" | "beat")
            && let Some(id) = parts.next()
            && is_beat_token(id)
        {
            return Some(id.to_string());
        }
    }
    None
}

const MONTAGE_SCHEMA_KEYS: &[&str] = &[
    "after",
    "along",
    "at",
    "beat",
    "beats",
    "blur",
    "camera",
    "cameras",
    "cast",
    "companion",
    "cue",
    "cues",
    "cut",
    "cuts",
    "directed",
    "duration",
    "end",
    "eye",
    "eyes",
    "face",
    "focus",
    "forward",
    "fov",
    "frame",
    "frames",
    "from",
    "fstop",
    "gaze",
    "hand",
    "hands",
    "head",
    "in",
    "kind",
    "lens",
    "light",
    "lights",
    "line",
    "lines",
    "look",
    "looks",
    "loop",
    "mark",
    "mood",
    "moods",
    "name",
    "offset",
    "out",
    "pan",
    "people",
    "person",
    "place",
    "player",
    "pose",
    "prop",
    "props",
    "right",
    "roll",
    "scene",
    "shot",
    "shots",
    "speed",
    "spot",
    "spots",
    "start",
    "starts",
    "still",
    "take",
    "target",
    "text",
    "tilt",
    "time",
    "to",
    "turn",
    "until",
    "up",
    "view",
    "wait",
    "waits",
    "who",
];

fn detect_montage_beat(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix('"')?;
    let end = rest.find('"')?;
    let key = &rest[..end];
    let after_key = rest[end + 1..].trim_start();
    if !after_key.starts_with(':') {
        return None;
    }
    // Likely a cue or beat key (maps to an object `{` or uses an underscore / non-schema identifier).
    if !is_beat_token(key) || MONTAGE_SCHEMA_KEYS.iter().any(|k| k.eq_ignore_ascii_case(key)) {
        return None;
    }
    if after_key[1..].trim_start().starts_with('{') || key.contains('_') {
        return Some(key.to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BeatSummary, BridgeSummary, CutSummary};

    fn sample_plan() -> PlanSummary {
        PlanSummary {
            scene: "Opening".into(),
            key: "v2".into(),
            fps: 30,
            frames: 300,
            beats: vec![
                BeatSummary { id: "intro".into(), start: 0, end: 60, kind: "Cue".into() },
                BeatSummary { id: "door".into(), start: 80, end: 140, kind: "Line".into() },
            ],
            bridges: vec![BridgeSummary { from: 0, to: 1, start: 60, end: 80 }],
            cuts: vec![CutSummary { frame: 0, directed: true, fov: 75.0, eyes: false }],
            people: Vec::new(),
        }
    }

    #[test]
    fn parses_anchors_and_resolves_beat_offset_against_new_plan() {
        let plan = sample_plan();
        // Beat + offset resolves against the new plan's beat start, even with an older fallback frame.
        let a = parse_anchor("door +14f (beeld 40)");
        assert_eq!(a.beat.as_deref(), Some("door"));
        assert_eq!(a.offset, 14);
        assert_eq!(a.frame, Some(40));
        assert_eq!(a.resolve(&plan), 94);

        // If a beat shrank, offset clamps inside the beat instead of overshooting into the next beat.
        let clamped = parse_anchor("door +999f");
        assert_eq!(clamped.resolve(&plan), 139);

        // Unknown beat falls back to frame number or timecode.
        let fallback = parse_anchor("removed_beat +5f (beeld 120)");
        assert_eq!(fallback.resolve(&plan), 120);

        let tc = parse_anchor("00:02:15");
        assert_eq!(tc.resolve(&plan), 75);

        let raw_frame = parse_anchor("f250");
        assert_eq!(raw_frame.resolve(&plan), 250);

        // Numeric and non-ASCII beat tokens work in `beat +offsetf` anchors.
        let num_beat = parse_anchor("123 +5f");
        assert_eq!(num_beat.beat.as_deref(), Some("123"));
        assert_eq!(num_beat.offset, 5);
        let unicode_beat = parse_anchor("scène_één +2f");
        assert_eq!(unicode_beat.beat.as_deref(), Some("scène_één"));
        assert_eq!(unicode_beat.offset, 2);

        // Diff fallback handles scene paths containing spaces (Git appends a trailing tab).
        let spaced_diff = "\
--- a/BuildData/Story/Old Hall/Old Hall.yarn\t
+++ b/BuildData/Story/Old Hall/Old Hall.yarn\t
@@ -1 +1 @@
+A: Hi #line:hall_1
";
        let spaced = extract_story_diff_scenes(spaced_diff);
        assert_eq!(spaced.get("Old Hall").and_then(|b| b.as_deref()), Some("hall_1"));
    }

    #[test]
    fn parses_regie_fix_lines_and_pasted_blocks() {
        let entry = parse_regie_fix_line(
            "  - Regie-Fix: Opening | door +14f | Camera iets naar rechts gezet [note:abc123] ",
            Some("deadbeef1234"),
            Some("2026-12-30T14:22:00+01:00"),
            0,
            FixSource::Trailer,
        )
        .unwrap();
        assert_eq!(entry.id, "git:deadbeef1234:0");
        assert_eq!(entry.scene, "Opening");
        assert_eq!(entry.anchor.beat.as_deref(), Some("door"));
        assert_eq!(entry.anchor.offset, 14);
        assert_eq!(entry.summary, "Camera iets naar rechts gezet");
        assert_eq!(entry.note_id.as_deref(), Some("abc123"));
        assert_eq!(entry.short_commit(), Some("deadbee"));
        assert_eq!(entry.short_date().as_deref(), Some("30-12 14:22"));

        // Exported `[notitie-id: <id>]` with a space after the colon round-trips literally.
        let spaced_tag =
            parse_regie_fix_line("Regie-Fix: Opening | door | Licht bijgesteld [notitie-id: deadbeef99]", None, None, 0, FixSource::Pasted).unwrap();
        assert_eq!(spaced_tag.note_id.as_deref(), Some("deadbeef99"));
        assert_eq!(spaced_tag.summary, "Licht bijgesteld");

        // Diff fallback prefers added lines over deleted lines when a Yarn line is renamed.
        let rename_diff = "\
--- a/BuildData/Story/Opening/Opening.yarn
+++ b/BuildData/Story/Opening/Opening.yarn
@@ -1 +1 @@
-A: Old #line:old_beat
+A: New #line:new_beat
";
        let renamed = extract_story_diff_scenes(rename_diff);
        assert_eq!(renamed.get("Opening").and_then(|b| b.as_deref()), Some("new_beat"));

        let pasted = parse_pasted_fixes(
            "Hier is wat ik heb gefixed:\nRegie-Fix: Opening | beeld 42 | Licht zachter gemaakt (note:n1)\nRegie-Fix: Hall | Hand valt niet meer door tafel\n",
            "Opening",
        );
        assert_eq!(pasted.len(), 2);
        assert_eq!(pasted[0].anchor.frame, Some(42));
        assert_eq!(pasted[0].note_id.as_deref(), Some("n1"));
        assert_eq!(pasted[1].scene, "Hall");
        assert_eq!(pasted[1].summary, "Hand valt niet meer door tafel");

        let json_pasted = parse_pasted_fixes(r#"[{"beat":"door","offset":6,"summary":"Blik op spreker","note_id":"n2"}]"#, "Opening");
        assert_eq!(json_pasted.len(), 1);
        assert_eq!(json_pasted[0].scene, "Opening");
        assert_eq!(json_pasted[0].anchor.beat.as_deref(), Some("door"));
        assert_eq!(json_pasted[0].anchor.offset, 6);
    }

    #[test]
    fn loads_hybrid_git_fixes_from_trailers_and_story_diff_fallback() {
        let dir = std::env::temp_dir().join(format!("heaven-regie-git-fixes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("BuildData/Story/Opening")).unwrap();
        fs::create_dir_all(dir.join("BuildData/Story/Hall")).unwrap();

        let git = |args: &[&str]| {
            let status = Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(args)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?} failed");
        };

        git(&["init"]);
        fs::write(dir.join("BuildData/Story/Opening/Opening.yarn"), "A: Hi #line:intro\n").unwrap();
        fs::write(dir.join("BuildData/Story/Opening/montage.json"), "{}\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "Initial scene"]);

        // Commit 2: modifies Hall.yarn WITHOUT a Regie-Fix trailer -> picked up via GitDiff fallback.
        fs::write(dir.join("BuildData/Story/Hall/Hall.yarn"), "A: Look here #line:hall_look\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "Adjust Hall dialogue timing"]);

        // Commit 3: explicit Regie-Fix trailer (should NOT also emit a duplicate GitDiff entry for Opening).
        fs::write(dir.join("BuildData/Story/Opening/montage.json"), "{\"cues\": {\"door\": {\"fov\": 55}}}\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "Fix Opening framing\n\nRegie-Fix: Opening | door +14f | Camera iets naar rechts [note:n42]"]);

        let fixes = load_git_fixes(&dir, &["Opening".into(), "Hall".into()]);
        assert_eq!(fixes[0].source, FixSource::Trailer);
        assert_eq!(fixes[0].scene, "Opening");
        assert_eq!(fixes[0].anchor.beat.as_deref(), Some("door"));
        assert_eq!(fixes[0].anchor.offset, 14);
        assert_eq!(fixes[0].note_id.as_deref(), Some("n42"));
        assert!(!fixes.iter().any(|f| f.source == FixSource::GitDiff && f.scene == "Opening" && f.commit == fixes[0].commit));

        let hall = fixes.iter().find(|f| f.scene == "Hall").expect("Hall fallback fix");
        assert_eq!(hall.source, FixSource::GitDiff);
        assert_eq!(hall.anchor.beat.as_deref(), Some("hall_look"));
        assert_eq!(hall.summary, "Adjust Hall dialogue timing");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fix_store_round_trips() {
        let dir = std::env::temp_dir().join(format!("heaven-regie-fix-store-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("seen_fixes.json");
        assert_eq!(read_fix_store(&path).unwrap(), FixStore::default());

        let mut store = FixStore::default();
        store.statuses.insert("git:abc:0".into(), FixStatus::Accepted);
        store.statuses.insert("git:def:0".into(), FixStatus::Replied);
        store.pasted = parse_pasted_fixes("Regie-Fix: Opening | f10 | Helderder licht", "Opening");
        save_fix_store(&path, &store).unwrap();
        assert_eq!(read_fix_store(&path).unwrap(), store);

        let _ = fs::remove_dir_all(&dir);
    }
}
