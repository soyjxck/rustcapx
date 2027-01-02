//! What comments and import notes say about single runs.
//!
//! A line that is only true for some runs of a session starts with their numbers, counted from 1:
//! "Run 2: " or "Runs 1-3: ". Importers write their notes like that, and a merge does with all it
//! takes over from its sources. When runs are taken out of a session, such a line goes with them
//! and gets their new numbers, or it stays behind with the others. Text without a number is about
//! the whole record and goes with every run.

use super::distinct;
use super::provenance::{Record, Source, gather, names};
use crate::model::{Run, Session};
use std::ops::Range;

/// The words of the notes that a merge makes about all of its runs, see [`Verdict`].
const DIFFERENT: &str = "The runs come from different ";
const SAME: &str = " is the same recording as run ";
const TWICE: &str = " and counts twice in a figure over all runs";

/// How a note begins that is older than a cut of its run. It stands behind the number of the run.
pub(crate) const BEFORE_CUT: &str = "Before the cut: ";

/// The runs as a reader counts them.
fn run_label(runs: &Range<usize>) -> String {
    if runs.len() == 1 {
        format!("Run {}", runs.end)
    } else {
        format!("Runs {}-{}", runs.start + 1, runs.end)
    }
}

/// Splits a line that starts with the numbers of some of the `count` runs of a session. With other
/// numbers it is text like any other.
fn labelled(line: &str, count: usize) -> Option<(Range<usize>, &str)> {
    let (label, text) = line.strip_prefix("Run")?.split_once(": ")?;
    let (first, last) = match label.strip_prefix(' ') {
        Some(number) => (number, number),
        None => label.strip_prefix("s ")?.split_once('-')?,
    };
    let first: usize = first.parse().ok()?;
    let last: usize = last.parse().ok()?;
    ((1..=last).contains(&first) && last <= count).then(|| (first - 1..last, text))
}

/// A line about runs of a session that has `count` of them. A single one needs no number.
fn numbered(runs: &Range<usize>, count: usize, text: &str) -> String {
    if count == 1 {
        text.to_owned()
    } else {
        format!("{}: {text}", run_label(runs))
    }
}

/// A note of a source, as a group says it in which the source has these runs.
pub(super) fn relabel(note: &str, runs: &Range<usize>) -> String {
    match labelled(note, runs.len()) {
        Some((own, text)) => {
            let own = runs.start + own.start..runs.start + own.end;
            format!("{}: {text}", run_label(&own))
        }
        None => format!("{}: {note}", run_label(runs)),
    }
}

/// Where the runs of a range are among the picked ones, as stretches of neighbours.
fn places(picks: &[usize], runs: &Range<usize>) -> Vec<Range<usize>> {
    let mut places: Vec<Range<usize>> = Vec::new();
    for (place, run) in picks.iter().enumerate() {
        if !runs.contains(run) {
            continue;
        }
        match places.last_mut() {
            Some(last) if last.end == place => last.end += 1,
            _ => places.push(place..place + 1),
        }
    }
    places
}

/// What a merge writes about a source, or about neighbours that say the same.
#[derive(Clone)]
struct Note {
    /// The positions of these sources in their list.
    sources: Range<usize>,
    /// Their runs in the group.
    runs: Range<usize>,
    title: String,
    text: String,
    /// What it says about single ones of the runs.
    details: Vec<(Range<usize>, String)>,
    /// How the first version wrote it, which left the numbers inside a nested group as they were.
    former: String,
}

impl Note {
    fn new(position: usize, source: &Source) -> Self {
        let record = &source.record;
        let mut text = Vec::new();
        let mut details = Vec::new();
        for remark in record.remarks(source.total()) {
            let lines = match remark {
                Remark::Record(line) => {
                    text.push(line);
                    continue;
                }
                Remark::Runs(runs, line) => vec![(runs, line)],
                Remark::Sources(note) => note.lines(),
            };
            let lines = lines.into_iter();
            details.extend(lines.filter_map(|(runs, line)| Some((source.place(&runs)?, line))));
        }
        let runs = source.runs();
        let mut former = distinct([record.title.as_str(), record.comment.as_str()]).join(" - ");
        if !former.is_empty() {
            former = format!("{}: {former}", run_label(&runs));
        }
        Self {
            sources: position..position + 1,
            runs,
            title: record.titles(),
            text: text.join("\n").trim().to_owned(),
            details,
            former,
        }
    }

    /// Whether the next source has nothing else to say.
    fn covers(&self, next: &Self) -> bool {
        self.runs.end == next.runs.start && self.says_the_same(next)
    }

    fn says_the_same(&self, other: &Self) -> bool {
        self.details.is_empty()
            && other.details.is_empty()
            && (&self.title, &self.text) == (&other.title, &other.text)
    }

    fn lines(&self) -> Vec<(Range<usize>, String)> {
        let head = distinct([self.title.as_str(), self.text.as_str()]).join(" - ");
        let mut lines = Vec::new();
        if !head.is_empty() {
            lines.push((self.runs.clone(), head));
        }
        lines.extend(self.details.iter().cloned());
        lines
    }

    fn written(&self) -> String {
        let lines = self.lines();
        let lines = lines
            .iter()
            .map(|(runs, line)| format!("{}: {line}", run_label(runs)));
        lines.collect::<Vec<_>>().join("\n")
    }

    /// The length of the note in a text that starts with it and says nothing more in its last line.
    fn length_in(&self, text: &str) -> Option<usize> {
        let forms = [self.written(), self.former.clone()];
        let is_there = |form: &&String| {
            let rest = text.strip_prefix(form.as_str());
            !form.is_empty() && rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('\n'))
        };
        forms.iter().find(is_there).map(String::len)
    }
}

/// What a merge writes about its sources, in the order of their runs.
fn notes(sources: &[Source]) -> Vec<Note> {
    let mut notes: Vec<Note> = Vec::new();
    for (position, source) in sources.iter().enumerate() {
        let note = Note::new(position, source);
        match notes.last_mut() {
            Some(last) if last.covers(&note) => {
                last.sources.end = note.sources.end;
                last.runs.end = note.runs.end;
                last.former.clear();
            }
            _ => notes.push(note),
        }
    }
    notes
}

/// Whether one text is true for all sources, which then needs neither numbers nor titles.
fn agree(notes: &[Note]) -> bool {
    let first = notes.first();
    first.is_none_or(|first| notes.iter().all(|note| first.says_the_same(note)))
}

/// The comment of a group: the title and the comment of every source with its runs, unless all
/// agree.
pub(super) fn comment(sources: &[Source]) -> String {
    let notes = notes(sources);
    if agree(&notes) {
        let first = notes.into_iter().next();
        return first.map(|note| note.text).unwrap_or_default();
    }
    let notes = notes.iter().map(Note::written);
    notes
        .filter(|note| !note.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// A piece of a comment.
enum Remark {
    /// About the whole record.
    Record(String),
    /// About some of its runs, which it named by their numbers.
    Runs(Range<usize>, String),
    /// About sources, just as a merge wrote it.
    Sources(Note),
}

impl Record {
    /// What the comment says about the picked ones of its `runs`, with the numbers these get.
    ///
    /// `sources` are what the choice leaves of those of the record, and `from` has the former
    /// position of each.
    pub(super) fn comment_about(
        &self,
        runs: usize,
        picks: &[usize],
        from: &[usize],
        sources: &[Source],
    ) -> String {
        let notes = notes(sources);
        let is_one_text = agree(&notes);
        let mut told = vec![false; notes.len()];
        let mut lines: Vec<String> = Vec::new();
        for remark in self.remarks(runs) {
            match remark {
                Remark::Record(text) => lines.push(text),
                Remark::Runs(about, text) => {
                    let places = places(picks, &about).into_iter();
                    lines.extend(places.map(|runs| numbered(&runs, picks.len(), &text)));
                }
                Remark::Sources(former) => {
                    for (index, note) in notes.iter().enumerate() {
                        let mut from = from[note.sources.clone()].iter();
                        if told[index] || !from.any(|source| former.sources.contains(source)) {
                            continue;
                        }
                        let line = match (is_one_text, told.contains(&true)) {
                            (false, _) => note.written(),
                            (true, false) => note.text.clone(),
                            (true, true) => String::new(),
                        };
                        told[index] = true;
                        lines.extend(Some(line).filter(|line| !line.is_empty()));
                    }
                }
            }
        }
        lines.join("\n").trim().to_owned()
    }

    /// Somebody may have edited the comment after a merge wrote it. What it says about a source now
    /// counts, so the source takes it over. With `forget`, a source also loses what the comment
    /// does not say any more.
    pub(super) fn adopt_edits(&mut self, runs: usize, forget: bool) {
        if self.sources.is_empty() {
            return;
        }
        let remarks = self.remarks(runs);
        let is_unchanged = |position: usize| {
            remarks.iter().any(|remark| match remark {
                Remark::Sources(note) => note.sources.contains(&position),
                Remark::Record(_) | Remark::Runs(..) => false,
            })
        };
        for (position, source) in self.sources.iter_mut().enumerate() {
            if is_unchanged(position) {
                continue;
            }
            let (own, title) = (source.runs(), source.record.titles());
            let mut lines = Vec::new();
            let mut details = Vec::new();
            for remark in &remarks {
                let Remark::Runs(about, text) = remark else {
                    continue;
                };
                // A second line about all runs of a group is that of a group in it.
                let is_head = lines.is_empty() || own.len() == 1;
                if is_head && about.start <= own.start && own.end <= about.end {
                    lines.push(without_title(text, &title).to_owned());
                } else if let Some(runs) = source.position(about) {
                    details.push(format!("{}: {text}", run_label(&runs)));
                }
            }
            lines.append(&mut details);
            if !lines.is_empty() {
                let total = source.total();
                source.record.comment = lines.join("\n");
                source.record.adopt_edits(total, forget);
            } else if forget {
                source.record.forget_comments();
            }
        }
    }

    /// Takes the comment apart, which counts the `runs` of the record from 1.
    fn remarks(&self, runs: usize) -> Vec<Remark> {
        let mut notes = notes(&self.sources);
        if agree(&notes) {
            notes.clear();
        }
        // In the comment of a single run a number is part of the text.
        let runs = if runs > 1 { runs } else { 0 };
        let mut remarks: Vec<Remark> = Vec::new();
        // Whether the next line can belong to the number above.
        let mut is_open = false;
        let mut start = 0;
        while let Some(rest) = self.comment.get(start..) {
            let line = rest.split('\n').next().unwrap_or_default();
            let mut length = line.len();
            if let Some((about, text)) = labelled(line, runs) {
                let mut known = notes.iter().filter(|note| note.runs.start == about.start);
                let known = known.find_map(|note| Some((note, note.length_in(rest)?)));
                is_open = known.is_none();
                if let Some((note, whole)) = known {
                    length = whole;
                    remarks.push(Remark::Sources(note.clone()));
                } else {
                    remarks.push(Remark::Runs(about, text.to_owned()));
                }
            } else {
                match remarks.last_mut() {
                    Some(Remark::Runs(_, text)) if is_open => add_line(text, line),
                    Some(Remark::Record(text)) => add_line(text, line),
                    _ => remarks.push(Remark::Record(line.to_owned())),
                }
            }
            start += length + 1;
        }
        if is_open && let Some(Remark::Runs(_, text)) = remarks.last_mut() {
            let general = take_general_part(text, &notes);
            remarks.extend(general.map(Remark::Record));
        }
        remarks
    }

    /// The title that the runs were recorded under, if they share one, and that of the record.
    fn titles(&self) -> String {
        distinct([self.original_title(), self.title.as_str()]).join(" - ")
    }

    fn original_title(&self) -> &str {
        let mut titles = self
            .sources
            .iter()
            .map(|source| source.record.original_title());
        let first = titles.next().unwrap_or_default();
        if first.trim().is_empty() || titles.any(|title| title != first) {
            &self.title
        } else {
            first
        }
    }

    fn forget_comments(&mut self) {
        self.comment.clear();
        for source in &mut self.sources {
            source.record.forget_comments();
        }
    }
}

fn add_line(text: &mut String, line: &str) {
    text.push('\n');
    text.push_str(line);
}

/// What stands behind the title of a source in a line about it.
fn without_title<'a>(line: &'a str, title: &str) -> &'a str {
    match line.strip_prefix(title) {
        Some("") => "",
        Some(rest) => rest.strip_prefix(" - ").unwrap_or(line),
        None => line,
    }
}

/// Takes the part below a blank line out of the last text with a number, since it can be about all
/// runs again. What one of the sources says is not.
fn take_general_part(text: &mut String, notes: &[Note]) -> Option<String> {
    let lines: Vec<&str> = text.split('\n').collect();
    let blank = lines.iter().position(|line| line.trim().is_empty())?;
    let notes: Vec<String> = notes.iter().map(Note::written).collect();
    let known = notes.iter().flat_map(|note| note.split('\n'));
    let known: Vec<&str> = known.filter(|line| !line.trim().is_empty()).collect();
    let last_known = lines.iter().rposition(|line| known.contains(line));
    let end = last_known.map_or(blank, |last| blank.max(last + 1));
    if end == lines.len() {
        return None;
    }
    let (own, general) = (lines[..end].join("\n"), lines[end..].join("\n"));
    *text = own;
    Some(general)
}

/// A warning that still applies after a choice of runs.
struct Applicable<'a> {
    /// As the session has it.
    line: &'a str,
    /// The runs it names by their numbers, if it does, and what it says about them.
    about: Option<Range<usize>>,
    text: &'a str,
}

/// The warnings of a session that are also about the picked ones of its runs. Those of [`verdicts`]
/// are left out.
fn applicable<'a>(session: &'a Session, picks: &[usize]) -> Vec<Applicable<'a>> {
    // A list of streams names those that are not there any more.
    let others = names_of_others(&session.runs, picks);
    let names_others = |text: &str| others.iter().any(|name| has_word(text, name));
    let warnings = session.warnings.iter().map(|line| {
        let (about, text) = match labelled(line, session.runs.len()) {
            Some((about, text)) => (Some(about), text),
            None => (None, line.as_str()),
        };
        Applicable { line, about, text }
    });
    warnings
        .filter(|Applicable { about, text, .. }| {
            Verdict::read(text).is_none()
                && match about {
                    // Whoever wrote the number knew which run it is about.
                    Some(run) if run.len() == 1 => picks.contains(&run.start),
                    Some(runs) => {
                        picks.iter().any(|pick| runs.contains(pick)) && !names_others(text)
                    }
                    None => !names_others(text),
                }
        })
        .collect()
}

/// The warnings of a session about the picked ones of its runs, with the numbers these get. Those
/// of [`verdicts`] are left out.
pub(super) fn warnings_about(session: &Session, picks: &[usize]) -> Vec<String> {
    let count = picks.len();
    let mut kept = Vec::new();
    for Applicable { about, text, .. } in applicable(session, picks) {
        match about {
            Some(run) if run.len() == 1 => {
                let places = (0..count).filter(|place| run.contains(&picks[*place]));
                kept.extend(places.map(|place| numbered(&(place..place + 1), count, text)));
            }
            Some(runs) => {
                let places = places(picks, &runs).into_iter();
                kept.extend(places.map(|runs| numbered(&runs, count, text)));
            }
            None => kept.push(text.to_owned()),
        }
    }
    kept
}

/// What the warnings of a session say about the picked ones of its runs, each of which is picked
/// once, with the numbers that the runs have in the session. [`project`](super::project) gives the
/// same warnings the numbers of the selection.
pub(crate) fn warnings_in_place(session: &Session, picks: &[usize]) -> Vec<String> {
    if picks.iter().copied().eq(0..session.runs.len()) {
        return session.warnings.clone();
    }
    let selected: Vec<_> = picks.iter().map(|&pick| (session, pick)).collect();
    let applicable = applicable(session, picks).into_iter();
    let mut kept: Vec<String> = applicable.map(|warning| warning.line.to_owned()).collect();
    kept.extend(verdicts_by(session, picks, &gather(&selected), |place| {
        picks[place] + 1
    }));
    kept
}

/// Says of a warning about the `count` runs of a session that it is older than a cut of them. It can
/// name times, lines and counts that only the whole runs have.
pub(super) fn before_cut(warning: &str, count: usize) -> String {
    let (label, text) = match labelled(warning, count) {
        Some((runs, text)) => (format!("{}: ", run_label(&runs)), text),
        None => (String::new(), warning),
    };
    // A verdict is about the runs as they are now, and recognized by its words.
    if text.starts_with(BEFORE_CUT) || Verdict::read(text).is_some() {
        warning.to_owned()
    } else {
        format!("{label}{BEFORE_CUT}{text}")
    }
}

/// What only those runs are called that are not picked.
fn names_of_others<'a>(runs: &'a [Run], picks: &[usize]) -> Vec<&'a str> {
    let names = |run: &'a Run| [run.id.application.as_str(), run.id.swap_chain.as_str()];
    let picked: Vec<&str> = picks
        .iter()
        .filter_map(|pick| runs.get(*pick))
        .flat_map(names)
        .collect();
    let others = runs.iter().enumerate();
    let others = others.filter(|(index, _)| !picks.contains(index));
    // A shorter name can be an ordinary word.
    others
        .flat_map(|(_, run)| names(run))
        .filter(|name| name.len() > 2 && !picked.contains(name))
        .collect()
}

fn has_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(start, _)| {
        let (before, after) = (&text[..start], &text[start + word.len()..]);
        !before.ends_with(char::is_alphanumeric) && !after.starts_with(char::is_alphanumeric)
    })
}

/// A warning that a merge gives about its runs together. It says nothing about other runs, not even
/// about a part of these.
enum Verdict<'a> {
    /// The runs come from different ones of these.
    Different(&'a str),
    /// The first run is the same recording as the second one. Both are counted from 1.
    Repeated(usize, usize),
}

impl<'a> Verdict<'a> {
    fn read(warning: &'a str) -> Option<Self> {
        if let Some(rest) = warning.strip_prefix(DIFFERENT) {
            return Some(Self::Different(rest.split_once(": ")?.0));
        }
        let (run, rest) = warning.strip_prefix("Run ")?.split_once(SAME)?;
        let first = rest.strip_suffix(TWICE)?;
        Some(Self::Repeated(run.parse().ok()?, first.parse().ok()?))
    }
}

/// Points out that the runs do not have the same application, processor or graphics card.
pub(super) fn different(what: &str, names: &[&str]) -> Option<String> {
    (names.len() > 1).then(|| format!("{DIFFERENT}{what}: {}", names.join(" / ")))
}

/// Points out that a run repeats an earlier one. Both are counted from 1.
pub(super) fn repeated(run: usize, first: usize) -> String {
    format!("Run {run}{SAME}{first}{TWICE}")
}

/// The verdicts of a merge that are still true for the picked ones of its runs, which come from
/// these sources.
pub(super) fn verdicts(session: &Session, picks: &[usize], sources: &[Source]) -> Vec<String> {
    verdicts_by(session, picks, sources, |place| place + 1)
}

/// The same with the numbers that `number` has for the places of the picked runs.
fn verdicts_by(
    session: &Session,
    picks: &[usize],
    sources: &[Source],
    number: impl Fn(usize) -> usize,
) -> Vec<String> {
    let mut found = Vec::new();
    for warning in &session.warnings {
        match Verdict::read(warning) {
            Some(Verdict::Different(what)) => {
                let runs = picks.iter().filter_map(|pick| session.runs.get(*pick));
                let names = match what {
                    "applications" => distinct(runs.map(|run| run.id.application.as_str())),
                    "CPUs" => names(sources, 0),
                    "GPUs" => names(sources, 1),
                    _ => Vec::new(),
                };
                found.extend(different(what, &names));
            }
            Some(Verdict::Repeated(run, first)) => {
                // Parts of the same number are the same parts, since every run is cut alike.
                let places = |run: usize| {
                    let picks = picks.iter().enumerate();
                    picks
                        .filter(move |(_, pick)| run.checked_sub(1) == Some(**pick))
                        .map(|(place, _)| number(place))
                };
                let pairs = places(run).zip(places(first));
                found.extend(pairs.map(|(run, first)| repeated(run.max(first), run.min(first))));
            }
            None => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{combine, extract, extract_parts, project, warnings_for_run};
    use crate::model::StreamId;

    fn stream(application: &str, swap_chain: &str) -> Run {
        Run {
            id: StreamId {
                application: application.into(),
                pid: 7,
                swap_chain: swap_chain.into(),
            },
            ..Run::default()
        }
    }

    fn session(runs: Vec<Run>, warnings: &[&str]) -> Session {
        Session {
            title: "Harbor".into(),
            runs,
            warnings: warnings.iter().map(|&text| text.into()).collect(),
            ..Session::default()
        }
    }

    /// The warnings for some of the runs, given by their indices.
    fn kept(session: &Session, picks: &[usize]) -> Vec<String> {
        let runs = picks.iter().map(|&pick| (pick, Run::default()));
        extract(session, runs.collect()).warnings
    }

    #[test]
    fn a_line_with_numbers_of_the_session_is_about_these_runs() {
        assert_eq!(labelled("Run 2: a: b", 3), Some((1..2, "a: b")));
        assert_eq!(labelled("Runs 1-3: text", 3), Some((0..3, "text")));
        for line in [
            "Run 4: not one of them",
            "Runs 2-4: neither",
            "Run 0: nor this",
            "Runs 3-2: backwards",
            "Run two: a word",
            "Running: late",
            "Run 2 without a colon",
            "The run 2: text",
            "",
        ] {
            assert_eq!(labelled(line, 3), None, "{line}");
        }
        assert_eq!(run_label(&(1..2)), "Run 2");
        assert_eq!(run_label(&(0..3)), "Runs 1-3");
    }

    #[test]
    fn a_warning_goes_with_its_runs_and_gets_their_numbers() {
        let source = session(
            vec![stream("game.exe", "0xA1"); 4],
            &[
                "Run 1: first",
                "Runs 2-3: middle",
                "Run 3: third",
                "Run 9: is not one of them",
                "all",
            ],
        );

        let all = "all".to_owned();
        let odd = "Run 9: is not one of them".to_owned();
        assert_eq!(
            warnings_for_run(&source, 0),
            ["first".to_owned(), odd.clone(), all.clone()]
        );
        assert_eq!(kept(&source, &[3]), [odd.clone(), all.clone()]);
        assert_eq!(
            kept(&source, &[1, 3]),
            ["Run 1: middle".to_owned(), odd.clone(), all.clone()]
        );
        // The parts that a cut leaves of the third run follow each other.
        assert_eq!(
            kept(&source, &[0, 2, 2]),
            [
                "Run 1: first".to_owned(),
                "Runs 2-3: middle".to_owned(),
                "Run 2: third".to_owned(),
                "Run 3: third".to_owned(),
                odd,
                all,
            ]
        );
        assert_eq!(kept(&source, &[0, 1, 2, 3]), source.warnings);
    }

    #[test]
    fn a_warning_that_names_another_stream_stays_behind() {
        let list = "The process presented with 2 swap chains, each a run of its own. Frames: 90 \
                    for 0xA1, 4 for 0xB2.";
        let source = session(
            vec![stream("game.exe", "0xA1"), stream("game.exe", "0xB2")],
            &[list, "Run 2: later than 0xA1", "game.exe closed early"],
        );

        assert_eq!(warnings_for_run(&source, 0), ["game.exe closed early"]);
        // The number says that this one is about the second run.
        let second = ["later than 0xA1", "game.exe closed early"];
        assert_eq!(warnings_for_run(&source, 1), second);
        assert_eq!(kept(&source, &[0, 1]), source.warnings);

        // In a merge the list has the numbers of both streams, and still names only one of them.
        let other = session(vec![stream("other.exe", "0xC3")], &[]);
        let both = combine(&[&other, &source], "Both").unwrap();
        assert_eq!(both.warnings[0], format!("Runs 2-3: {list}"));
        let part = extract(&both, vec![(1, Run::default())]);
        assert_eq!(part.warnings, ["game.exe closed early"]);
        let part = extract(&both, vec![(1, Run::default()), (2, Run::default())]);
        assert_eq!(part.warnings[0], format!("Runs 1-2: {list}"));

        assert!(has_word("in 0xA1.", "0xA1") && has_word("0xA1", "0xA1"));
        assert!(!has_word("in 0xA10, 10xA1", "0xA1"));
    }

    #[test]
    fn warnings_of_a_choice_keep_the_numbers_of_the_session() {
        let on = |card: &str, warnings: &[&str]| Session {
            gpu: card.into(),
            ..session(vec![stream("game.exe", "0xA1")], warnings)
        };
        let sources = [
            on("RTX 4090", &["first"]),
            on("RX 9070 XT", &["second"]),
            on("RX 9070 XT", &["third"]),
            on("Arc B390", &[]),
        ];
        let mut all = combine(&sources.each_ref(), "Cards").unwrap();
        all.warnings.insert(3, "Runs 2-4: a stretch".into());
        all.warnings.insert(4, "all".into());
        all.warnings.push(repeated(3, 2));

        // As if the others were not there, but under the same numbers.
        assert_eq!(
            warnings_in_place(&all, &[1, 2]),
            [
                "Run 2: second",
                "Run 3: third",
                "Runs 2-4: a stretch",
                "all",
                &repeated(3, 2),
            ]
        );
        assert_eq!(
            warnings_in_place(&all, &[0, 3]),
            [
                "Run 1: first",
                "Runs 2-4: a stretch",
                "all",
                "The runs come from different GPUs: RTX 4090 / Arc B390",
            ]
        );
        assert_eq!(warnings_in_place(&all, &[0, 1, 2, 3]), all.warnings);

        // The selection itself counts them anew, and says as much.
        for picks in [&[1, 2][..], &[0, 3], &[2], &[0, 2, 3]] {
            let mut part = all.clone();
            project(&mut part, picks);
            let in_place = warnings_in_place(&all, picks);
            assert_eq!(in_place.len(), part.warnings.len(), "{picks:?}");
        }
    }

    #[test]
    fn the_warnings_of_a_part_are_from_before_the_cut() {
        let on = |card: &str, warnings: &[&str]| Session {
            gpu: card.into(),
            ..session(vec![stream("game.exe", "0xA1")], warnings)
        };
        let gap = "GPU Power [W] has no reading from 0.0 to 22.5 s of the run";
        let pair = [on("RTX 4090", &[gap]), on("RX 9070 XT", &[])];
        let pair = combine(&pair.each_ref(), "Pair").unwrap();
        let parts = |session: &Session, picks: &[usize]| {
            let parts = picks.iter().map(|&pick| (pick, Run::default()));
            extract_parts(session, parts.collect())
        };

        let cut = parts(&pair, &[0, 1]);
        // What a merge found out is still true, and a later choice has to recognize both.
        let cards = "The runs come from different GPUs: RTX 4090 / RX 9070 XT";
        let old = format!("{BEFORE_CUT}{gap}");
        assert_eq!(cut.warnings, [format!("Run 1: {old}"), cards.to_owned()]);
        assert_eq!(kept(&cut, &[0]), [old.as_str()]);
        assert_eq!(kept(&cut, &[1]), Vec::<String>::new());
        // A second cut says no more than the first one.
        let again = [format!("Run 1: {old}"), format!("Run 2: {old}")];
        assert_eq!(parts(&cut, &[0, 0]).warnings, again);
        // Runs that are only taken out are as they were.
        assert_eq!(kept(&pair, &[0]), [gap]);
    }

    #[test]
    fn what_a_merge_found_out_is_found_out_again_for_other_runs() {
        let on = |card: &str, application: &str| Session {
            gpu: card.into(),
            ..session(vec![stream(application, "")], &[])
        };
        let sources = [
            on("RTX 4090", "game.exe"),
            on("RX 9070 XT", "game.exe"),
            on("Arc B390", "launcher.exe"),
        ];
        let sources = sources.each_ref();
        let mut all = combine(&sources, "Cards").unwrap();
        let cards = "The runs come from different GPUs: RTX 4090 / RX 9070 XT / Arc B390";
        let programs = "The runs come from different applications: game.exe / launcher.exe";
        assert_eq!(all.warnings, [programs, cards]);
        // As if the first and the last run were the same recording.
        all.warnings.push(repeated(3, 1));

        assert_eq!(kept(&all, &[0]), Vec::<String>::new());
        assert_eq!(
            kept(&all, &[0, 1]),
            ["The runs come from different GPUs: RTX 4090 / RX 9070 XT"]
        );
        let ends = kept(&all, &[0, 0, 2, 2]);
        assert_eq!(ends[0], programs);
        assert_eq!(
            ends[1],
            "The runs come from different GPUs: RTX 4090 / Arc B390"
        );
        assert_eq!(ends[2..], [repeated(3, 1), repeated(4, 2)]);

        // A merge of merges asks once, for all runs together.
        let nested = combine(&[&all, sources[0]], "Nested").unwrap();
        let asked = nested.warnings.iter().filter(|text| text.contains("GPUs"));
        assert_eq!(asked.collect::<Vec<_>>(), [cards]);
    }
}
