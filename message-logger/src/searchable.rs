//! The parts of searching the log that need nothing from Sunbird, so that the
//! host tests can reach them: which rows SQL may skip, and what a text or a
//! file counts as.

use std::{
   collections::{
      BTreeSet,
      HashMap,
   },
   ops::Range,
};

use message_search::{
   Channel,
   Has,
   Is,
   Mention,
   Message,
   Name,
   Params,
};

/// Milliseconds from the Unix epoch to 2015, where snowflake time starts.
const DISCORD_EPOCH: u64 = 1_420_070_400_000;

/// The most values the `LIKE` patterns and time ranges bind between them.
/// Channel IDs have [`MOST_CHANNELS`] of their own, and the fixed pattern for
/// roles is one value more. The host's SQLite takes 1024, but refuses
/// an expression more than 100 deep, which a long chain of `AND` or `OR` is,
/// and every `LIKE` is one more pass over each row.
const MOST_VALUES: usize = 48;

/// The most channel IDs one condition lists. `IN` looks a value up instead of
/// trying each, and is one level deep however long, so only the host's limit of
/// 1024 values is in the way.
const MOST_CHANNELS: usize = 500;

/// The longest text worth looking for in SQL. SQLite refuses a pattern of
/// 50,000 bytes.
const LONGEST_PATTERN: usize = 1000;

/// A condition on the columns of a saved row, with the text values its `?`
/// marks stand for, in order.
#[derive(Debug, PartialEq, Eq)]
pub struct Condition {
   pub sql:  String,
   pub args: Vec<String>,
}

/// Conditions that keep every row `params` could match. Using them is only
/// quicker: what they keep still has to be matched. Anything they cannot say
/// for sure is left out. `channels` names channels by ID, as for matching.
pub fn narrowing(params: &Params, channels: &HashMap<u64, String>) -> Vec<Condition> {
   let mut found = Narrowing::default();
   found.clause(params, channels);
   // After the clauses, since comparing a column is cheaper for SQLite than
   // reading through an entry, and worth more of the values.
   for group in params.required() {
      if group.iter().all(|text| text.len() <= LONGEST_PATTERN) {
         // Only letters and digits, so nothing needs escaping.
         found.any_like(patterns(&group));
      }
   }
   found.conditions
}

/// `LIKE` patterns for entries holding any of `texts`.
fn patterns(texts: &[String]) -> Vec<String> {
   texts.iter().map(|text| format!("%{text}%")).collect()
}

/// The conditions built so far.
#[derive(Default)]
struct Narrowing {
   conditions: Vec<Condition>,
   /// How many values their patterns bind.
   values:     usize,
}

impl Narrowing {
   /// Adds a condition, unless it is there already.
   fn add(&mut self, sql: String, args: Vec<String>) {
      let condition = Condition { sql, args };
      if !self.conditions.contains(&condition) {
         self.conditions.push(condition);
      }
   }

   /// Adds a condition binding values that each cost a level of the expression,
   /// unless that makes too many of them.
   fn add_within_limit(&mut self, sql: String, args: Vec<String>) {
      let values = self.values + args.len();
      if values <= MOST_VALUES {
         self.values = values;
         self.add(sql, args);
      }
   }

   /// Asks for an entry that fits any of `patterns`.
   fn any_like(&mut self, patterns: Vec<String>) {
      self.add_within_limit(
         format!("({})", vec!["entry LIKE ?"; patterns.len()].join(" OR ")),
         patterns,
      );
   }

   /// What the columns beside the entry, and the names of its JSON's keys, can
   /// tell of `params` and every clause joined to it.
   fn clause(&mut self, params: &Params, channels: &HashMap<u64, String>) {
      // "My roles" for someone with none matches nothing.
      let no_roles =
         |mention: &Mention| matches!(mention, Mention::Roles(roles) if roles.is_empty());
      if !params.mentions.is_empty() && params.mentions.iter().all(no_roles) {
         self.add("0".to_owned(), Vec::new());
      }
      // A clause asking only for roles. The list of them comes later, each a
      // `LIKE` that reads every row once more, which for someone in many
      // servers passes the time limit. Most messages mention no role, so this
      // goes first and spares them the list. It also stands in for a list too
      // long to make.
      let roles = |mention: &Mention| matches!(mention, Mention::Roles(_));
      if params.mentions.iter().all(roles) && !params.mentions.iter().all(no_roles) {
         // The list in the saved message, which is JSON inside the entry's
         // JSON: after `[` comes the `\` of a string's quote, or a digit, but
         // not the `]` of an empty list.
         self.add("entry GLOB ?".to_owned(), vec![
            r#"*mention_roles\":[[][\0-9]*"#.to_owned(),
         ]);
      }
      // A silent delete is a delete.
      if !params.is.is_empty()
         && params
            .is
            .iter()
            .all(|is| matches!(is, Is::Deleted | Is::Silent))
      {
         self.add("deleted = 1".to_owned(), Vec::new());
      }
      if !params.channels.is_empty() {
         self.channels(&params.channels, channels);
      }
      if !params.sent.is_empty() {
         self.sent(&params.sent);
      }
      // Only an edit has a change that says whether it removed something.
      if !params.is.is_empty() && params.is.iter().all(|&is| is == Is::Edited) {
         self.any_like(vec!["%removed%".to_owned()]);
      }
      // The saved message is JSON inside the entry's JSON, so its quotes are
      // escaped. Both are written without spaces.
      if !params.mentions.is_empty() && params.mentions.iter().all(|m| *m == Mention::Everyone) {
         self.any_like(vec![r#"%mention_everyone\":true%"#.to_owned()]);
      }
      if !params.has.is_empty() {
         self.has(&params.has);
      }
      for also in &params.also {
         self.clause(also, channels);
      }
   }

   /// Something every message carrying one of `has` has in its entry.
   fn has(&mut self, has: &[Has]) {
      // An embed's type, as `embedded` reads it. The quotes are escaped, the
      // saved message being JSON inside the entry's JSON.
      const IMAGE: &str = r#"%\"type\":\"image\"%"#;
      const VIDEO: &str = r#"%\"type\":\"video\"%"#;
      const GIFV: &str = r#"%\"type\":\"gifv\"%"#;
      let mut patterns = Vec::new();
      for has in has {
         let kinds: &[&str] = match has {
            Has::Link => &["%http%"],
            // Each attached file has a name.
            Has::File | Has::Sound => &["%filename%"],
            Has::Image => &["%filename%", IMAGE, GIFV],
            Has::Video => &["%filename%", VIDEO, GIFV],
            Has::Sticker => &["%sticker_items%"],
            // Every saved message lists its embeds, even when it has none.
            Has::Embed => return,
            // A kind added to the library since. Nothing is known about where
            // it shows in an entry, so none may be skipped.
            _ => return,
         };
         for &kind in kinds {
            let pattern = kind.to_owned();
            if !patterns.contains(&pattern) {
               patterns.push(pattern);
            }
         }
      }
      self.any_like(patterns);
   }

   /// The IDs that `wanted` stands for, going by the same test as the search.
   fn channels(&mut self, wanted: &[Name], channels: &HashMap<u64, String>) {
      let search = Params {
         channels: wanted.to_vec(),
         ..Params::default()
      };
      let named = channels.iter().filter_map(|(&id, name)| {
         let message = Message {
            channel: Some(Channel {
               id,
               name: Some(name),
            }),
            ..Message::default()
         };
         search.matches(&message).then_some(id)
      });
      // An ID stands for a channel whether or not it has a name.
      let ids = wanted.iter().filter_map(|name| {
         match name {
            Name::Id(id) => Some(*id),
            Name::Text(_) => None,
         }
      });
      let ids: BTreeSet<u64> = named.chain(ids).collect();
      if ids.is_empty() {
         self.add("0".to_owned(), Vec::new());
      } else if ids.len() <= MOST_CHANNELS {
         let marks = vec!["?"; ids.len()].join(",");
         self.add(
            format!("channel IN ({marks})"),
            ids.iter().map(|id| format!("{id:020}")).collect(),
         );
      }
   }

   /// The IDs of messages sent within any of `ranges`. An ID starts with when
   /// it was made, and the column pads it so that it sorts as a number.
   fn sent(&mut self, ranges: &[Range<u64>]) {
      let mut terms = Vec::new();
      let mut args = Vec::new();
      for range in ranges {
         // Too late for any ID.
         let Some(from) = first_id(range.start) else {
            continue;
         };
         let mut term = Vec::new();
         if from > 0 {
            term.push("id >= ?");
            args.push(format!("{from:020}"));
         }
         if let Some(to) = first_id(range.end) {
            term.push("id < ?");
            args.push(format!("{to:020}"));
         }
         // All of time.
         if term.is_empty() {
            return;
         }
         terms.push(format!("({})", term.join(" AND ")));
      }
      if terms.is_empty() {
         self.add("0".to_owned(), Vec::new());
      } else {
         self.add_within_limit(format!("({})", terms.join(" OR ")), args);
      }
   }
}

/// The lowest ID a message sent at `ms` or later can have, if there is one.
fn first_id(ms: u64) -> Option<u64> {
   let since = ms.saturating_sub(DISCORD_EPOCH);
   (since <= u64::MAX >> 22).then_some(since << 22)
}

/// Whether `text` holds a web link.
pub fn has_link(text: &str) -> bool {
   let text = text.to_ascii_lowercase();
   text.contains("http://") || text.contains("https://")
}

/// What an embed of this type shows, for a picture or video posted as a link.
/// Discord draws those as it does attached ones, and its search counts them.
pub fn embedded(kind: &str) -> &'static [Has] {
   match kind {
      "image" => &[Has::Image],
      "video" => &[Has::Video],
      "gifv" => &[Has::Image, Has::Video],
      _ => &[],
   }
}

/// What an attached file is besides a file, going by its content type, or by
/// its name where it has none.
pub fn media(content_type: Option<&str>, filename: &str) -> Option<Has> {
   if let Some(kind) = content_type.filter(|kind| !kind.is_empty()) {
      return match kind.split_once('/')?.0 {
         "image" => Some(Has::Image),
         "video" => Some(Has::Video),
         "audio" => Some(Has::Sound),
         _ => None,
      };
   }
   let (_, extension) = filename.rsplit_once('.')?;
   match extension.to_ascii_lowercase().as_str() {
      "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "bmp" | "heic" => Some(Has::Image),
      "mp4" | "mov" | "webm" | "mkv" | "avi" | "m4v" => Some(Has::Video),
      "mp3" | "ogg" | "opus" | "wav" | "flac" | "m4a" | "aac" => Some(Has::Sound),
      _ => None,
   }
}

/// What to do about a page of history that the database could not read.
#[derive(Debug, PartialEq, Eq)]
pub enum Retry {
   /// Read half as many rows.
   Smaller,
   /// Drop the narrowing and read as many as were asked for.
   Unnarrowed,
   GiveUp,
}

/// `limit` rows were asked for, `failed` counts the failures in a row with this
/// narrowing or without any, and `narrowed` says which.
pub fn retry(limit: u64, failed: u32, narrowed: bool) -> Retry {
   // A query that runs out of time looking for matches reads as far whatever
   // its page, so halving twice is enough to tell that from too large a page.
   if narrowed && (failed > 2 || limit <= 1) {
      Retry::Unnarrowed
   } else if limit > 1 {
      Retry::Smaller
   } else {
      Retry::GiveUp
   }
}
