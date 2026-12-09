//! Chat history and coach memory, persisted next to `tricoach.toml`.
//!
//! Every conversation is kept in one JSON file (`chat-history.json`), and the
//! durable facts the coach should remember between chats live in a plain
//! markdown file (`memory.md`). Both survive restarts and can be read or edited
//! by hand.
//!
//! The memory file is what keeps prompts small: old conversations are not
//! replayed into every request, only the notes worth remembering are.

use std::path::PathBuf;

use anyhow::{Context, Result};
use chrono::{DateTime, Local, Utc};
use serde::{Deserialize, Serialize};

use crate::calendar::WorkoutProposal;

/// File holding every conversation, in the same directory as `tricoach.toml`.
pub const HISTORY_FILE: &str = "chat-history.json";
/// Plain markdown file of the facts the coach keeps between conversations.
pub const MEMORY_FILE: &str = "memory.md";

const MAX_CONVERSATIONS: usize = 200;
const MAX_MESSAGES: usize = 400;
const MAX_MESSAGE_CHARS: usize = 20_000;
const MAX_NOTE_CHARS: usize = 300;
const MAX_NOTES: usize = 200;
/// How much of the memory file goes into a prompt (the newest notes win).
pub const MAX_MEMORY_PROMPT_CHARS: usize = 4_000;
const MEMORY_HEADING: &str = "# Coach memory";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}

impl Role {
    /// Gemini calls the assistant side `model`.
    pub fn gemini_name(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "model",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
    /// When the message was stored, as UTC.
    pub at: DateTime<Utc>,
    /// A session the coach designed and the athlete can still confirm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<WorkoutProposal>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub messages: Vec<Message>,
}

/// What the history list needs, without the messages themselves.
#[derive(Debug, Clone, Serialize)]
pub struct ConversationSummary {
    pub id: String,
    pub title: String,
    pub updated_at: DateTime<Utc>,
    pub message_count: usize,
}

/// Conversations and memory on disk, in `data_dir`.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: data_dir.into(),
        }
    }

    fn history_path(&self) -> PathBuf {
        self.dir.join(HISTORY_FILE)
    }

    fn memory_path(&self) -> PathBuf {
        self.dir.join(MEMORY_FILE)
    }

    /// Every stored conversation, newest first. A read failure is logged and
    /// treated as "no history", never as an empty history to overwrite.
    pub fn list(&self) -> Vec<ConversationSummary> {
        let mut all = match self.load_all() {
            Ok(all) => all,
            Err(err) => {
                eprintln!("could not read the chat history: {err:#}");
                return Vec::new();
            }
        };
        all.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        all.into_iter()
            .map(|conversation| ConversationSummary {
                id: conversation.id,
                title: conversation.title,
                updated_at: conversation.updated_at,
                message_count: conversation.messages.len(),
            })
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<Conversation> {
        match self.load_all() {
            Ok(all) => all.into_iter().find(|conversation| conversation.id == id),
            Err(err) => {
                eprintln!("could not read the chat history: {err:#}");
                None
            }
        }
    }

    /// Appends one question and its answer to `id`, or starts a conversation
    /// named after `first_question` when `id` is unknown.
    pub fn append_exchange(
        &self,
        id: Option<&str>,
        first_question: &str,
        user: Message,
        assistant: Message,
    ) -> Result<Conversation> {
        self.append_exchange_titled(id, None, first_question, user, assistant)
    }

    /// Like [`Self::append_exchange`], but a new conversation can be given an
    /// explicit title. The scheduled weekly review uses its date, so a week is
    /// never written twice.
    pub fn append_exchange_titled(
        &self,
        id: Option<&str>,
        title: Option<&str>,
        first_question: &str,
        user: Message,
        assistant: Message,
    ) -> Result<Conversation> {
        let mut all = self.load_all()?;
        let now = Utc::now();

        let index = id.and_then(|id| {
            all.iter()
                .position(|conversation| conversation.id == id)
        });

        let index = match index {
            Some(index) => index,
            None => {
                all.push(Conversation {
                    id: new_id(),
                    title: match title {
                        Some(title) => title.to_string(),
                        None => title_from(first_question),
                    },
                    created_at: now,
                    updated_at: now,
                    messages: Vec::new(),
                });
                all.len() - 1
            }
        };

        let conversation = &mut all[index];
        conversation.messages.push(user);
        conversation.messages.push(assistant);
        if conversation.messages.len() > MAX_MESSAGES {
            let excess = conversation.messages.len() - MAX_MESSAGES;
            conversation.messages.drain(..excess);
        }
        for message in &mut conversation.messages {
            if message.content.chars().count() > MAX_MESSAGE_CHARS {
                message.content = message.content.chars().take(MAX_MESSAGE_CHARS).collect();
            }
        }
        conversation.updated_at = now;
        let saved = conversation.clone();

        all.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        all.truncate(MAX_CONVERSATIONS);
        self.save_all(&all)?;

        Ok(saved)
    }

    /// True when a conversation with exactly this title exists. The scheduled
    /// weekly review encodes its date in the title and checks this first.
    pub fn has_title(&self, title: &str) -> bool {
        self.list()
            .iter()
            .any(|conversation| conversation.title == title)
    }

    pub fn delete(&self, id: &str) -> Result<bool> {
        let mut all = self.load_all()?;
        let before = all.len();
        all.retain(|conversation| conversation.id != id);
        if all.len() == before {
            return Ok(false);
        }
        self.save_all(&all)?;
        Ok(true)
    }

    /// The raw memory file, or an empty string when nothing is saved yet.
    pub fn memory(&self) -> String {
        std::fs::read_to_string(self.memory_path()).unwrap_or_default()
    }

    /// The part of the memory file that fits in a prompt. When it is too long
    /// the oldest notes are dropped and the newest kept.
    pub fn memory_for_prompt(&self) -> String {
        let text = self.memory();
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return String::new();
        }

        let count = trimmed.chars().count();
        if count <= MAX_MEMORY_PROMPT_CHARS {
            return trimmed.to_string();
        }

        let tail: String = trimmed
            .chars()
            .skip(count - MAX_MEMORY_PROMPT_CHARS)
            .collect();
        match tail.find('\n') {
            Some(offset) => tail[offset + 1..].trim().to_string(),
            None => tail.trim().to_string(),
        }
    }

    pub fn write_memory(&self, text: &str) -> Result<()> {
        std::fs::create_dir_all(&self.dir)
            .with_context(|| format!("could not create {}", self.dir.display()))?;
        std::fs::write(self.memory_path(), text)
            .with_context(|| format!("could not write {}", self.memory_path().display()))
    }

    /// Stores the facts the coach asked to remember, newest last, skipping
    /// duplicates. Returns how many notes were actually added.
    pub fn add_memory_notes(&self, notes: &[String]) -> Result<usize> {
        let mut entries: Vec<String> = self
            .memory()
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("- "))
            .map(str::to_string)
            .collect();

        let mut added = 0;
        for note in notes {
            let note = clean_note(note);
            if note.is_empty() || entries.iter().any(|entry| entry.ends_with(&note)) {
                continue;
            }
            entries.push(format!("- {}: {note}", Local::now().format("%Y-%m-%d")));
            added += 1;
        }

        if added == 0 {
            return Ok(0);
        }

        if entries.len() > MAX_NOTES {
            let excess = entries.len() - MAX_NOTES;
            entries.drain(..excess);
        }

        self.write_memory(&format!("{MEMORY_HEADING}\n\n{}\n", entries.join("\n")))?;
        Ok(added)
    }

    fn load_all(&self) -> Result<Vec<Conversation>> {
        let path = self.history_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("could not read {}", path.display()))?;
        if text.trim().is_empty() {
            return Ok(Vec::new());
        }
        serde_json::from_str(&text).with_context(|| format!("invalid history in {}", path.display()))
    }

    fn save_all(&self, conversations: &[Conversation]) -> Result<()> {
        std::fs::create_dir_all(&self.dir)
            .with_context(|| format!("could not create {}", self.dir.display()))?;
        let text = serde_json::to_string(conversations).context("could not serialise the history")?;

        // Write beside the real file and rename, so a crash mid-write cannot
        // leave a half-written history behind.
        let path = self.history_path();
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, text)
            .with_context(|| format!("could not write {}", temp.display()))?;
        std::fs::rename(&temp, &path)
            .with_context(|| format!("could not replace {}", path.display()))
    }
}

fn new_id() -> String {
    let now = Utc::now();
    format!(
        "{}-{:x}",
        now.format("%Y%m%d-%H%M%S"),
        now.timestamp_subsec_nanos()
    )
}

/// A conversation is named after the first line of its first question.
fn title_from(question: &str) -> String {
    let line = question.lines().find(|line| !line.trim().is_empty()).unwrap_or("");
    let mut title: String = line.trim().chars().take(80).collect();
    if line.trim().chars().count() > 80 {
        title.push('…');
    }
    if title.is_empty() {
        "New conversation".to_string()
    } else {
        title
    }
}

/// One memory note: a single trimmed line of at most `MAX_NOTE_CHARS`.
fn clean_note(note: &str) -> String {
    let mut line = note.trim().trim_start_matches('-').trim().replace('\n', " ");
    while line.contains("  ") {
        line = line.replace("  ", " ");
    }
    if line.chars().count() > MAX_NOTE_CHARS {
        line = line.chars().take(MAX_NOTE_CHARS).collect();
        line.pop();
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration as StdDuration;

    fn store(name: &str) -> Store {
        let dir = std::env::temp_dir().join(format!(
            "tempo-history-test-{name}-{}-{:x}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        Store::new(dir)
    }

    fn message(role: Role, content: &str) -> Message {
        Message {
            role,
            content: content.into(),
            at: Utc::now(),
            proposal: None,
        }
    }

    #[test]
    fn an_exchange_creates_a_conversation_named_after_the_question() {
        let store = store("create");
        let conversation = store
            .append_exchange(
                None,
                "How should I taper?",
                message(Role::User, "How should I taper?"),
                message(Role::Assistant, "Cut volume, keep intensity."),
            )
            .unwrap();

        assert_eq!(conversation.title, "How should I taper?");
        assert_eq!(conversation.messages.len(), 2);

        let listed = store.list();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, conversation.id);
        assert_eq!(listed[0].message_count, 2);
    }

    #[test]
    fn an_explicit_title_is_kept_and_can_be_looked_up() {
        let store = store("titled");
        let conversation = store
            .append_exchange_titled(
                None,
                Some("Weekly review · 2026-12-06"),
                "Write my weekly review...",
                message(Role::User, "Write my weekly review..."),
                message(Role::Assistant, "Solid week."),
            )
            .unwrap();

        assert_eq!(conversation.title, "Weekly review · 2026-12-06");
        assert!(store.has_title("Weekly review · 2026-12-06"));
        assert!(!store.has_title("Weekly review · 2026-12-13"));
    }

    #[test]
    fn a_follow_up_lands_in_the_same_conversation() {
        let store = store("follow-up");
        let first = store
            .append_exchange(
                None,
                "First question",
                message(Role::User, "First question"),
                message(Role::Assistant, "First answer"),
            )
            .unwrap();

        let second = store
            .append_exchange(
                Some(&first.id),
                "Second question",
                message(Role::User, "Second question"),
                message(Role::Assistant, "Second answer"),
            )
            .unwrap();

        assert_eq!(second.id, first.id);
        assert_eq!(second.title, "First question");
        assert_eq!(second.messages.len(), 4);
        assert_eq!(store.list().len(), 1);
    }

    #[test]
    fn an_unknown_id_starts_a_new_conversation_instead_of_failing() {
        let store = store("unknown-id");
        let conversation = store
            .append_exchange(
                Some("does-not-exist"),
                "Fresh start",
                message(Role::User, "Fresh start"),
                message(Role::Assistant, "Hello"),
            )
            .unwrap();

        assert_eq!(conversation.title, "Fresh start");
        assert_ne!(conversation.id, "does-not-exist");
    }

    #[test]
    fn conversations_are_listed_newest_first() {
        let store = store("order");
        store
            .append_exchange(
                None,
                "Older",
                message(Role::User, "Older"),
                message(Role::Assistant, "One"),
            )
            .unwrap();
        std::thread::sleep(StdDuration::from_millis(2));
        store
            .append_exchange(
                None,
                "Newer",
                message(Role::User, "Newer"),
                message(Role::Assistant, "Two"),
            )
            .unwrap();

        let listed = store.list();
        assert_eq!(listed[0].title, "Newer");
        assert_eq!(listed[1].title, "Older");
    }

    #[test]
    fn deleting_removes_only_the_named_conversation() {
        let store = store("delete");
        let keep = store
            .append_exchange(
                None,
                "Keep",
                message(Role::User, "Keep"),
                message(Role::Assistant, "Okay"),
            )
            .unwrap();
        std::thread::sleep(StdDuration::from_millis(2));
        let drop = store
            .append_exchange(
                None,
                "Drop",
                message(Role::User, "Drop"),
                message(Role::Assistant, "Bye"),
            )
            .unwrap();

        assert!(store.delete(&drop.id).unwrap());
        assert!(!store.delete(&drop.id).unwrap());
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.list()[0].id, keep.id);
    }

    #[test]
    fn memory_notes_are_appended_without_duplicates() {
        let store = store("memory");
        let added = store
            .add_memory_notes(&[
                "Racing Ironman Canada on 2027-07-25".into(),
                "Left knee niggle, avoid downhill repeats".into(),
            ])
            .unwrap();
        assert_eq!(added, 2);

        let added = store
            .add_memory_notes(&["Left knee niggle, avoid downhill repeats".into()])
            .unwrap();
        assert_eq!(added, 0);

        let memory = store.memory();
        assert!(memory.starts_with(MEMORY_HEADING), "{memory}");
        assert!(memory.contains("Racing Ironman Canada"), "{memory}");
        assert_eq!(memory.matches("knee niggle").count(), 1, "{memory}");
    }

    #[test]
    fn the_prompt_memory_keeps_the_newest_notes() {
        let store = store("memory-cap");
        let long = format!("oldest{}", "x".repeat(MAX_MEMORY_PROMPT_CHARS));
        store
            .write_memory(&format!("{MEMORY_HEADING}\n\n- 2026-01-01: {long}\n- 2026-12-06: newest note\n"))
            .unwrap();

        let prompt_memory = store.memory_for_prompt();
        assert!(prompt_memory.contains("newest note"), "{prompt_memory}");
        assert!(prompt_memory.chars().count() <= MAX_MEMORY_PROMPT_CHARS);
    }

    #[test]
    fn a_long_question_is_shortened_into_a_title() {
        let title = title_from(&format!("\n  {}\nsecond line", "a".repeat(100)));
        assert_eq!(title.chars().count(), 81);
        assert!(title.ends_with('…'));
        assert!(!title.contains("second"));
    }
}
