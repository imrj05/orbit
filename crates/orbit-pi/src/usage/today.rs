//! Today's spend for the sidebar footer, without the Usage index.
//!
//! The index parses and keeps every session ever written, so it only loads
//! when Usage opens (#228). The footer needs one day: a file last written
//! before local midnight holds none of it and is never opened, and a file that
//! grew is read from where the last pass stopped. Only totals are kept.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead as _, BufReader, Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde_json::Value;

use super::collect::{now_ms, parse_iso_ms, parse_request, MAX_FILE_BYTES};
use super::model::local_day_start;
use crate::menubar::Spend;

/// A streaming agent writes constantly; the footer does not need each write.
const RESCAN_INTERVAL: Duration = Duration::from_secs(3);

/// How much of the text before the resume point is compared, so a file that
/// was rewritten rather than appended to is read again from the top.
const TAIL_BYTES: usize = 64;

#[derive(Default)]
struct FileToday {
    len: u64,
    mtime_ms: i64,
    /// Just past the last complete line read.
    offset: u64,
    tail: Vec<u8>,
    spend: Spend,
}

/// A finished read: the local day's start, and what was spent since.
type DaySpend = (i64, Spend);

/// Keeps today's spend current off the UI thread.
pub struct TodaySpend {
    /// `None` reads nothing (tests build the app without a session store).
    store: Option<PathBuf>,
    worker: Option<(Sender<i64>, Receiver<DaySpend>)>,
    latest: Option<DaySpend>,
    /// The day last asked for; a new day asks again at midnight.
    requested_day: Option<i64>,
    last_request: Option<Instant>,
    stale: bool,
}

impl TodaySpend {
    pub fn new(store: Option<PathBuf>) -> Self {
        Self {
            store,
            worker: None,
            latest: None,
            requested_day: None,
            last_request: None,
            stale: true,
        }
    }

    /// The session store changed; the next due [`Self::tick`] reads it.
    pub fn mark_stale(&mut self) {
        self.stale = true;
    }

    /// Today's spend, or `None` until the first read of this day lands.
    pub fn current(&self) -> Option<Spend> {
        let (day, spend) = self.latest?;
        (Some(day) == self.requested_day).then_some(spend)
    }

    /// Heartbeat: collect a finished read and start one when it is due. A
    /// write inside the rate limit stays marked, so the last one is never
    /// missed. Returns whether [`Self::current`] changed.
    pub fn tick(&mut self, visible: bool) -> bool {
        let before = self.current();
        if let Some((_, results)) = &self.worker {
            while let Ok(result) = results.try_recv() {
                self.latest = Some(result);
            }
        }
        if visible {
            self.request_if_due(local_day_start(now_ms()));
        }
        before != self.current()
    }

    fn request_if_due(&mut self, day: i64) {
        let new_day = self.requested_day != Some(day);
        let rested = self
            .last_request
            .is_none_or(|last| last.elapsed() >= RESCAN_INTERVAL);
        if !new_day && !(self.stale && rested) {
            return;
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        let (requests, _) = self.worker.get_or_insert_with(|| spawn_worker(store));
        if requests.send(day).is_ok() {
            self.requested_day = Some(day);
            self.last_request = Some(Instant::now());
            self.stale = false;
        }
    }
}

fn spawn_worker(store: PathBuf) -> (Sender<i64>, Receiver<DaySpend>) {
    let (requests, request_rx) = mpsc::channel::<i64>();
    let (result_tx, results) = mpsc::channel();
    std::thread::Builder::new()
        .name("orbit-today-spend".into())
        .spawn(move || {
            let mut files = HashMap::new();
            let mut files_day = None;
            while let Ok(mut day) = request_rx.recv() {
                while let Ok(newer) = request_rx.try_recv() {
                    day = newer;
                }
                if files_day != Some(day) {
                    files.clear();
                    files_day = Some(day);
                }
                let spend = read_day(&store, day, &mut files);
                if result_tx.send((day, spend)).is_err() {
                    break;
                }
            }
        })
        .ok();
    (requests, results)
}

/// The spend recorded since `day_start_ms`, reading only what changed.
fn read_day(store: &Path, day_start_ms: i64, files: &mut HashMap<PathBuf, FileToday>) -> Spend {
    let mut live = HashMap::new();
    for group in fs::read_dir(store).into_iter().flatten().flatten() {
        for file in fs::read_dir(group.path()).into_iter().flatten().flatten() {
            let path = file.path();
            if path
                .extension()
                .is_none_or(|extension| extension != "jsonl")
            {
                continue;
            }
            let Ok(meta) = file.metadata() else {
                continue;
            };
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_millis() as i64);
            if mtime_ms < day_start_ms || meta.len() > MAX_FILE_BYTES {
                continue;
            }
            let mut state = files.remove(&path).unwrap_or_default();
            if state.len != meta.len() || state.mtime_ms != mtime_ms {
                if meta.len() <= state.len {
                    state = FileToday::default();
                }
                let _ = read_new_lines(&path, day_start_ms, &mut state);
                state.len = meta.len();
                state.mtime_ms = mtime_ms;
            }
            live.insert(path, state);
        }
    }
    *files = live;
    let mut total = Spend::default();
    for file in files.values() {
        total.requests += file.spend.requests;
        total.tokens += file.spend.tokens;
        total.cost_usd += file.spend.cost_usd;
        total.priced += file.spend.priced;
    }
    total
}

/// Fold the complete lines after `state.offset` into `state`. A line still
/// being written is left for the next pass.
fn read_new_lines(path: &Path, day_start_ms: i64, state: &mut FileToday) -> std::io::Result<()> {
    let mut file = fs::File::open(path)?;
    if state.offset > 0 {
        let mut tail = vec![0; state.tail.len()];
        file.seek(SeekFrom::Start(state.offset - tail.len() as u64))?;
        if file.read_exact(&mut tail).is_err() || tail != state.tail {
            *state = FileToday::default();
        }
    }
    file.seek(SeekFrom::Start(state.offset))?;
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = reader.read_until(b'\n', &mut line)?;
        if line.last() != Some(&b'\n') {
            return Ok(());
        }
        state.offset += read as u64;
        state.tail = line[line.len().saturating_sub(TAIL_BYTES)..].to_vec();
        add_request(&line, day_start_ms, &mut state.spend);
    }
}

/// Add one session line when it is a request made today, by the same rules
/// the Usage index counts with.
fn add_request(line: &[u8], day_start_ms: i64, spend: &mut Spend) {
    let Ok(text) = std::str::from_utf8(line) else {
        return;
    };
    // Most of a session's bytes are tool output; skip it unparsed.
    if !text.contains("\"assistant\"") {
        return;
    }
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return;
    };
    let message = &value["message"];
    if value["type"] != "message" || message["role"] != "assistant" {
        return;
    }
    let sent = message.get("timestamp").and_then(Value::as_i64);
    let written = value
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(parse_iso_ms);
    let Some(ts) = written.or(sent).filter(|ts| *ts >= day_start_ms) else {
        return;
    };
    if let Some(request) = parse_request(message, ts, 0, None, sent) {
        spend.requests += 1;
        spend.tokens += request.tokens.total;
        if let Some(cost) = request.cost_usd {
            spend.cost_usd += cost;
            spend.priced += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    const DAY: i64 = 1_789_084_800_000; // 2026-09-11T00:00:00Z

    fn request(time: &str, tokens: u64, cost: f64) -> String {
        format!(
            r#"{{"type":"message","timestamp":"{time}","message":{{"role":"assistant","provider":"p","model":"m","usage":{{"input":{tokens},"output":0,"cacheRead":0,"cacheWrite":0,"totalTokens":{tokens},"cost":{{"total":{cost}}}}},"stopReason":"stop","content":[]}}}}"#
        )
    }

    fn store() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let group = dir.path().join("--tmp-orbit--");
        fs::create_dir_all(&group).unwrap();
        (dir, group.join("a.jsonl"))
    }

    fn append(path: &Path, text: &str) {
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }

    #[test]
    fn counts_today_and_then_only_the_lines_that_were_added() {
        let (dir, session) = store();
        append(
            &session,
            &format!(
                "{}\n{}\n",
                request("2026-09-10T23:59:59.000Z", 900, 9.0),
                request("2026-09-11T09:00:00.000Z", 100, 0.5)
            ),
        );
        let mut files = HashMap::new();
        let spend = read_day(dir.path(), DAY, &mut files);
        assert_eq!((spend.requests, spend.tokens, spend.priced), (1, 100, 1));
        assert_eq!(spend.cost_usd, 0.5);

        // Half a line is not a request yet; the rest of it makes one.
        let next = request("2026-09-11T10:00:00.000Z", 20, 0.25);
        append(&session, &next[..40]);
        assert_eq!(read_day(dir.path(), DAY, &mut files).requests, 1);
        append(&session, &format!("{}\n", &next[40..]));
        let offset = files[&session].offset;
        let spend = read_day(dir.path(), DAY, &mut files);
        assert_eq!((spend.requests, spend.tokens), (2, 120));
        assert_eq!(files[&session].offset, offset + next.len() as u64 + 1);
    }

    #[test]
    fn a_rewritten_file_is_counted_afresh() {
        let (dir, session) = store();
        let line = |tokens| request("2026-09-11T09:00:00.000Z", tokens, 0.5);
        fs::write(&session, format!("{}\n", line(100))).unwrap();
        let mut files = HashMap::new();
        read_day(dir.path(), DAY, &mut files);
        fs::write(&session, format!("{}\n{}\n", line(200), line(300))).unwrap();
        let spend = read_day(dir.path(), DAY, &mut files);
        assert_eq!((spend.requests, spend.tokens), (2, 500));
        fs::remove_file(&session).unwrap();
        assert_eq!(read_day(dir.path(), DAY, &mut files), Spend::default());
    }

    /// Issue #228: the footer must not read the whole store.
    #[test]
    fn a_file_last_written_before_today_is_never_opened() {
        let (dir, session) = store();
        append(
            &session,
            &format!("{}\n", request("2026-09-11T09:00:00.000Z", 100, 0.5)),
        );
        let old = UNIX_EPOCH + Duration::from_millis(DAY as u64 - 1);
        let file = fs::File::options().write(true).open(&session).unwrap();
        file.set_modified(old).unwrap();
        let mut files = HashMap::new();
        assert_eq!(read_day(dir.path(), DAY, &mut files), Spend::default());
        assert!(files.is_empty());
    }

    #[test]
    fn a_hidden_sidebar_reads_nothing_and_a_visible_one_loads() {
        let (dir, session) = store();
        let now = chrono::Utc::now().to_rfc3339();
        append(&session, &format!("{}\n", request(&now, 100, 0.5)));
        let mut today = TodaySpend::new(Some(dir.path().to_path_buf()));
        assert!(!today.tick(false));
        assert!(today.worker.is_none());
        let started = Instant::now();
        while !today.tick(true) {
            assert!(started.elapsed() < Duration::from_secs(10), "no result");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(today.current().map(|spend| spend.tokens), Some(100));
    }
}
