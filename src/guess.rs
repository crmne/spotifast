//! The "Guess the song" game: a few seconds of a song from Liked Songs play,
//! and the player picks its name from four.
//!
//! This module holds the rules and the state; the page is in
//! [`crate::ui::guess`], and starting the playback is the app's.

use std::time::Instant;

/// How hard a game is: a shorter snippet, and wrong answers that are harder
/// to tell from the right one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Difficulty {
    /// Eight seconds and four answers picked at random.
    #[default]
    Easy,
    /// Five seconds, and some answers are by the same artist.
    Medium,
    /// Two and a half seconds, six answers, most by the same artist.
    Hard,
}

impl Difficulty {
    /// How much of a song plays, in milliseconds.
    pub fn snippet_ms(self) -> u32 {
        match self {
            Difficulty::Easy => 8_000,
            Difficulty::Medium => 5_000,
            Difficulty::Hard => 2_500,
        }
    }

    pub fn options(self) -> usize {
        match self {
            Difficulty::Hard => 6,
            _ => 4,
        }
    }

    /// The most wrong answers that are by the song's own artist.
    fn same_artist(self) -> usize {
        match self {
            Difficulty::Easy => 0,
            Difficulty::Medium => 2,
            Difficulty::Hard => 5,
        }
    }
}
/// How many songs a game asks about.
pub const ROUNDS: usize = 10;
/// Fewest songs a game can be made from: the answer and five others, for
/// the hardest level.
pub const MIN_POOL: usize = 6;

/// A song the game can ask about.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub uri: String,
    pub title: String,
    pub artists: String,
    /// The first artist alone, for finding songs by the same one.
    pub lead: String,
    pub duration_ms: u32,
}

impl Candidate {
    /// What an answer shows for it.
    pub fn label(&self) -> String {
        if self.artists.is_empty() {
            self.title.clone()
        } else {
            format!("{} \u{2014} {}", self.title, self.artists)
        }
    }
}

/// One round: the song, where its snippet starts, and four answers.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub song: Candidate,
    pub start_ms: u32,
    pub snippet_ms: u32,
    pub options: Vec<String>,
    /// The index in `options` of the song's own label.
    pub correct: usize,
}

/// Where a game stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Phase {
    /// Nothing started, or the game was left.
    #[default]
    Idle,
    /// A snippet plays and the answer is open.
    Listening,
    /// The answer was given: the index picked.
    Answered(usize),
    /// All rounds asked.
    Done,
}

#[derive(Default)]
pub struct Game {
    pub difficulty: Difficulty,
    /// The name is typed instead of picked from answers.
    pub typed: bool,
    /// A snippet length the player set, over the level's own.
    pub custom_snippet_ms: Option<u32>,
    /// Whether the last answer was right, for the typed kind to show.
    pub last_right: Option<bool>,
    pub phase: Phase,
    /// Rounds asked so far, the current one included.
    pub round: usize,
    pub score: usize,
    pub question: Option<Question>,
    /// Songs already asked this game.
    asked: Vec<String>,
    /// Set when the last start found too few songs to play with.
    pub too_few: bool,
    /// Set once the snippet was stopped, so it is stopped once.
    pub stopped: bool,
    /// When the round's playback was asked for.
    pub started_at: Option<Instant>,
}

impl Game {
    /// Whether the song's name is hidden: while the snippet is being guessed.
    pub fn hides_song(&self) -> bool {
        self.phase == Phase::Listening
    }

    /// How much of a song plays: what the player set, or the level's own.
    pub fn snippet_ms(&self) -> u32 {
        self.custom_snippet_ms
            .unwrap_or_else(|| self.difficulty.snippet_ms())
    }

    /// Starts over from the first round, with `pool` as the songs to use.
    /// Returns the question to play, or `None` with `too_few` set.
    pub fn begin(&mut self, pool: &[Candidate]) -> Option<Question> {
        *self = Game {
            difficulty: self.difficulty,
            typed: self.typed,
            custom_snippet_ms: self.custom_snippet_ms,
            ..Game::default()
        };
        self.next(pool)
    }

    /// Moves to the next round, or to the end after the last.
    pub fn next(&mut self, pool: &[Candidate]) -> Option<Question> {
        if self.round >= ROUNDS {
            self.phase = Phase::Done;
            self.question = None;
            return None;
        }
        let fresh: Vec<&Candidate> = pool
            .iter()
            .filter(|song| !self.asked.contains(&song.uri))
            .collect();
        // With every song asked, the game goes on from the whole pool.
        let source: Vec<&Candidate> = if fresh.is_empty() {
            pool.iter().collect()
        } else {
            fresh
        };
        let Some(question) = make_question(
            &source,
            pool,
            self.difficulty,
            self.typed,
            self.snippet_ms(),
        ) else {
            self.too_few = true;
            self.phase = Phase::Idle;
            self.question = None;
            return None;
        };
        self.too_few = false;
        self.round += 1;
        self.asked.push(question.song.uri.clone());
        self.phase = Phase::Listening;
        self.stopped = false;
        self.started_at = Some(Instant::now());
        self.question = Some(question.clone());
        Some(question)
    }

    /// Takes an answer for the open round. Returns whether it was right, or
    /// `None` when no round was open.
    pub fn answer(&mut self, picked: usize) -> Option<bool> {
        if self.phase != Phase::Listening {
            return None;
        }
        let right = self
            .question
            .as_ref()
            .is_some_and(|question| question.correct == picked);
        if right {
            self.score += 1;
        }
        self.phase = Phase::Answered(picked);
        self.last_right = Some(right);
        Some(right)
    }

    /// Takes a typed name for the open round. Returns whether it was right,
    /// or `None` when no round was open.
    pub fn answer_text(&mut self, text: &str) -> Option<bool> {
        if self.phase != Phase::Listening {
            return None;
        }
        let right = self
            .question
            .as_ref()
            .is_some_and(|question| name_matches(text, &question.song.title));
        if right {
            self.score += 1;
        }
        self.phase = Phase::Answered(0);
        self.last_right = Some(right);
        Some(right)
    }

    /// Gives up the open round: it counts as wrong and shows the song.
    pub fn give_up(&mut self) {
        if self.phase == Phase::Listening {
            self.phase = Phase::Answered(usize::MAX);
            self.last_right = Some(false);
        }
    }
}

/// Whether a typed name is the title: the same letters and digits whatever the
/// case and punctuation, with the "(feat. ...)" or "- Remastered" tail left
/// out, and one slip of the keys allowed in about six letters.
fn name_matches(typed: &str, title: &str) -> bool {
    let typed = squash(typed);
    if typed.is_empty() {
        return false;
    }
    let full = squash(title);
    let head = title.split(['(', '[']).next().unwrap_or(title);
    let short = squash(head.split(" - ").next().unwrap_or(head));
    let close = |name: &str| {
        let slips = name.chars().count() / 6;
        distance(&typed, name) <= slips
    };
    [full, short]
        .iter()
        .filter(|name| !name.is_empty())
        .any(|name| typed == *name || close(name))
}

/// Lower case letters and digits only, words joined by one space.
fn squash(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// How many single-letter changes turn `a` into `b`.
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (previous + usize::from(x != y))
                .min(row[j] + 1)
                .min(above + 1);
            previous = above;
        }
    }
    row[b.len()]
}

/// A question about one of `source`, with wrong answers from `pool`: at
/// harder levels, by the song's own artist where the pool has such songs.
fn make_question(
    source: &[&Candidate],
    pool: &[Candidate],
    difficulty: Difficulty,
    typed: bool,
    snippet_ms: u32,
) -> Option<Question> {
    // Typed, there are no answers to give: the song alone is asked about.
    let wanted = if typed { 0 } else { difficulty.options() - 1 };
    if source.is_empty() || pool.len() < wanted + 1 {
        return None;
    }
    let song = source[rand::random_range(0..source.len())].clone();
    let label = song.label();
    // The others in a random order. Answers in another writing system than
    // the song's would give it away (the one Japanese name among Latin ones),
    // so those come last. Then those by the song's artist, as far as the
    // level asks for.
    let writing = script(&label);
    let mut others: Vec<(bool, bool, u32, String)> = pool
        .iter()
        .filter(|other| other.label() != label)
        .map(|other| {
            let name = other.label();
            (
                !song.lead.is_empty() && other.lead == song.lead,
                script(&name) == writing,
                rand::random::<u32>(),
                name,
            )
        })
        .collect();
    others.sort_by_key(|(_, _, order, _)| *order);
    let mut picked: Vec<String> = Vec::new();
    let take = |picked: &mut Vec<String>, limit: usize, keep: &dyn Fn(bool, bool) -> bool| {
        for (artist, same_script, _, name) in &others {
            if picked.len() >= limit {
                break;
            }
            if keep(*artist, *same_script) && !picked.contains(name) {
                picked.push(name.clone());
            }
        }
    };
    take(&mut picked, difficulty.same_artist(), &|artist, same| {
        artist && same
    });
    take(&mut picked, wanted, &|_, same| same);
    take(&mut picked, wanted, &|_, _| true);
    if picked.len() < wanted {
        return None;
    }
    let correct = rand::random_range(0..=wanted);
    let mut options = picked;
    if typed {
        options.clear();
    } else {
        options.insert(correct, label);
    }
    Some(Question {
        start_ms: snippet_start(song.duration_ms, snippet_ms),
        snippet_ms,
        song,
        options,
        correct,
    })
}

/// The writing system a name is mostly in, to tell names that look alike from
/// names that do not.
fn script(name: &str) -> u8 {
    let mut found = 0;
    for letter in name.chars().filter(|letter| letter.is_alphabetic()) {
        let code = letter as u32;
        let this = match code {
            0x3040..=0x30ff => 1,                   // Hiragana, Katakana
            0xac00..=0xd7af | 0x1100..=0x11ff => 2, // Hangul
            0x4e00..=0x9fff | 0x3400..=0x4dbf => 3, // Han
            0x0400..=0x04ff => 4,                   // Cyrillic
            0x0600..=0x06ff => 5,                   // Arabic
            0x0e00..=0x0e7f => 6,                   // Thai
            0x0590..=0x05ff => 7,                   // Hebrew
            0x0370..=0x03ff => 8,                   // Greek
            _ => 0,                                 // Latin and the rest
        };
        // Kana in a name makes it Japanese, whatever Han it also holds.
        if this == 1 {
            return 1;
        }
        if found == 0 {
            found = this;
        }
    }
    found
}

/// Where in a song of `duration_ms` the snippet of `snippet_ms` starts: past
/// the intro, and early enough that all of it plays.
fn snippet_start(duration_ms: u32, snippet_ms: u32) -> u32 {
    let latest = duration_ms.saturating_sub(snippet_ms + 5_000);
    if latest < 10_000 {
        return 0;
    }
    rand::random_range(duration_ms / 8..=latest.max(duration_ms / 8)).min(latest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool(count: usize) -> Vec<Candidate> {
        (0..count)
            .map(|index| Candidate {
                uri: format!("spotify:track:{index}"),
                title: format!("Song {index}"),
                artists: format!("Artist {index}"),
                lead: format!("Artist {index}"),
                duration_ms: 200_000,
            })
            .collect()
    }

    #[test]
    fn a_question_has_four_different_answers_and_one_is_the_song() {
        let songs = pool(10);
        let mut game = Game::default();
        let question = game.begin(&songs).unwrap();
        assert_eq!(question.options.len(), 4);
        assert_eq!(question.options[question.correct], question.song.label());
        let mut unique = question.options.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), 4);
        assert!(question.start_ms + question.snippet_ms < question.song.duration_ms);
        assert_eq!(game.phase, Phase::Listening);
        assert!(game.hides_song());
    }

    #[test]
    fn the_hardest_level_asks_with_six_different_answers() {
        let songs = pool(12);
        let mut game = Game {
            difficulty: Difficulty::Hard,
            ..Game::default()
        };
        let question = game.begin(&songs).unwrap();
        assert_eq!(question.options.len(), 6);
        assert_eq!(question.options[question.correct], question.song.label());
        let mut unique = question.options.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), 6);
        assert_eq!(question.snippet_ms, 2_500);
        // The level is kept when a game starts over.
        game.begin(&songs).unwrap();
        assert_eq!(game.difficulty, Difficulty::Hard);
    }

    #[test]
    fn a_name_in_another_script_is_not_picked_while_others_will_do() {
        assert_eq!(script("Song \u{2014} Artist"), 0);
        assert_ne!(script("\u{5922}\u{3092}\u{898b}\u{305f}"), script("Dream"));
        // Kana makes a name Japanese even with Han in it.
        assert_eq!(script("\u{5922}\u{306e}\u{3088}\u{3046}"), 1);
        let mut songs = pool(12);
        songs[0].title = "\u{30e6}\u{30e1}".into();
        songs[0].lead = "\u{30a2}".into();
        for _ in 0..30 {
            let mut game = Game::default();
            let question = game.begin(&songs).unwrap();
            let japanese = question.options[question.correct] == songs[0].label();
            let shown = question
                .options
                .iter()
                .filter(|option| **option == songs[0].label())
                .count();
            // The one Japanese song shows only as the answer to itself.
            assert!(japanese || shown == 0, "{:?}", question.options);
        }
    }

    #[test]
    fn a_typed_name_may_differ_in_case_punctuation_and_a_tail() {
        assert!(name_matches("dream", "Dream"));
        assert!(name_matches("  DREAM!! ", "Dream (feat. Someone)"));
        assert!(name_matches("dream", "Dream - Remastered 2011"));
        assert!(name_matches("dreem machine", "Dream Machine"));
        assert!(!name_matches("nightmare", "Dream"));
        assert!(!name_matches("", "Dream"));
    }

    #[test]
    fn a_typed_game_asks_without_answers_and_scores_a_right_name() {
        let songs = pool(2);
        let mut game = Game {
            typed: true,
            custom_snippet_ms: Some(3_000),
            ..Game::default()
        };
        let question = game.begin(&songs).unwrap();
        assert!(question.options.is_empty());
        assert_eq!(question.snippet_ms, 3_000);
        let title = question.song.title.clone();
        assert_eq!(game.answer_text(&title), Some(true));
        assert_eq!(game.score, 1);
        assert!(game.typed);
        game.next(&songs);
        game.give_up();
        assert_eq!(game.last_right, Some(false));
        assert_eq!(game.score, 1);
    }

    #[test]
    fn too_few_songs_make_no_game() {
        let mut game = Game::default();
        assert!(game.begin(&pool(3)).is_none());
        assert!(game.too_few);
        assert_eq!(game.phase, Phase::Idle);
    }

    #[test]
    fn a_right_answer_scores_and_the_game_ends_after_the_last_round() {
        let songs = pool(20);
        let mut game = Game::default();
        game.begin(&songs).unwrap();
        for round in 1..=ROUNDS {
            let correct = game.question.as_ref().unwrap().correct;
            assert_eq!(game.answer(correct), Some(true));
            assert_eq!(game.answer(correct), None);
            assert_eq!(game.round, round);
            game.next(&songs);
        }
        assert_eq!(game.phase, Phase::Done);
        assert_eq!(game.score, ROUNDS);
    }

    #[test]
    fn a_wrong_answer_does_not_score() {
        let songs = pool(10);
        let mut game = Game::default();
        let question = game.begin(&songs).unwrap();
        let wrong = (question.correct + 1) % 4;
        assert_eq!(game.answer(wrong), Some(false));
        assert_eq!(game.score, 0);
        assert!(!game.hides_song());
    }

    #[test]
    fn a_short_song_starts_at_the_beginning() {
        assert_eq!(snippet_start(20_000, 8_000), 0);
    }
}
