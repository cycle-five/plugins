//! Searching the log: saved entries as the messages `message-search` matches,
//! and what "me", "my roles" and a channel's name stand for. Everything that
//! knows both the logger's entries and the search library is here, apart from
//! the plain parts in `searchable`.

use message_search::{
   Asker,
   Channel,
   Has,
   Is,
   Mentions,
   Message,
   Params,
   User,
};
use sunbird::plugin::json;

use super::{
   searchable::{
      has_link,
      media,
   },
   *,
};

/// A user as a saved message names them.
struct Person {
   id:           u64,
   username:     String,
   display_name: Option<String>,
}

impl Person {
   /// Someone known only by ID.
   fn unnamed(id: u64) -> Person {
      Person {
         id,
         username: String::new(),
         display_name: None,
      }
   }

   fn read(user: &json::Value) -> Option<Person> {
      let name = |key: &str| {
         user
            .get(key)
            .and_then(|name| name.text())
            .filter(|name| !name.is_empty())
      };
      Some(Person {
         id:           user.get("id")?.unsigned()?,
         username:     name("username").unwrap_or_default(),
         display_name: name("global_name"),
      })
   }

   fn user(&self) -> User<'_> {
      User {
         id:           self.id,
         username:     &self.username,
         display_name: self.display_name.as_deref(),
      }
   }
}

/// A logged message with what a search looks at, read once from its entry.
pub(super) struct Found {
   /// When the entry last gained history, which is what the log sorts by.
   #[expect(dead_code, reason = "a row's sort key, which nothing reads back yet")]
   pub(super) at:    u64,
   pub(super) id:    u64,
   pub(super) entry: Entry,
   author:           Option<Person>,
   channel_name:     Option<String>,
   mentions:         Vec<Person>,
   roles:            Vec<u64>,
   everyone:         bool,
   has:              Vec<Has>,
   is:               Vec<Is>,
}

impl Found {
   /// `channels` names channels by ID, as far as the search needs them.
   pub(super) fn new(at: u64, id: u64, entry: Entry, channels: &HashMap<u64, String>) -> Found {
      let snapshot = entry.message.as_deref().and_then(json::Value::parse);
      let list = |key: &str| {
         snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.get(key))
            .map(|list| list.items())
            .unwrap_or_default()
      };
      let author = snapshot
         .as_ref()
         .and_then(|snapshot| Person::read(&snapshot.get("author")?))
         .or_else(|| entry.author.map(Person::unnamed));
      let mentions = list("mentions").iter().filter_map(Person::read).collect();
      let roles = list("mention_roles")
         .iter()
         .filter_map(|role| role.unsigned())
         .collect();
      let everyone = snapshot
         .as_ref()
         .and_then(|snapshot| snapshot.get("mention_everyone")?.boolean())
         == Some(true);

      let files = if snapshot.is_some() {
         list("attachments")
            .iter()
            .map(|file| {
               let text = |key: &str| file.get(key).and_then(|value| value.text());
               media(
                  text("content_type").as_deref(),
                  &text("filename").unwrap_or_default(),
               )
            })
            .collect::<Vec<_>>()
      } else {
         entry
            .attachments
            .iter()
            .map(|file| media(None, &file.filename))
            .collect()
      };
      let mut has = Vec::new();
      if !files.is_empty() {
         has.push(Has::File);
      }
      has.extend(files.into_iter().flatten());
      if texts(&entry).any(has_link) {
         has.push(Has::Link);
      }
      if !list("embeds").is_empty() {
         has.push(Has::Embed);
      }
      if !list("sticker_items").is_empty() {
         has.push(Has::Sticker);
      }

      // The same tests as the labels the log draws.
      let mut is = Vec::new();
      if entry.deleted_at.is_some() {
         is.push(Is::Deleted);
         if entry.silent_at.is_some() {
            is.push(Is::Silent);
         }
      }
      if entry.changes.iter().any(|change| !change.removed) {
         is.push(Is::Edited);
      }

      Found {
         at,
         id,
         channel_name: entry
            .channel
            .and_then(|channel| channels.get(&channel).cloned()),
         entry,
         author,
         mentions,
         roles,
         everyone,
         has,
         is,
      }
   }

   /// This entry as search sees it.
   pub(super) fn message(&self) -> Message<'_> {
      Message {
         id:       self.id,
         author:   self.author.as_ref().map(Person::user),
         channel:  self.entry.channel.map(|id| {
            Channel {
               id,
               name: self.channel_name.as_deref(),
            }
         }),
         texts:    texts(&self.entry).collect(),
         mentions: Mentions {
            users:    self.mentions.iter().map(Person::user).collect(),
            roles:    self.roles.clone(),
            everyone: self.everyone,
         },
         has:      self.has.clone(),
         is:       self.is.clone(),
      }
   }
}

/// The current text and the earlier versions. The names of removed attachments
/// are not text anyone wrote.
fn texts(entry: &Entry) -> impl Iterator<Item = &str> {
   let earlier = entry
      .changes
      .iter()
      .filter(|change| !change.removed)
      .map(|change| change.text.as_str());
   iter::once(entry.content.as_str()).chain(earlier)
}

/// Who is searching.
#[expect(dead_code, reason = "read by the search box, which is not built yet")]
pub(super) struct Me {
   pub(super) asker:       Asker,
   /// False when the roles could not be read, so that "my roles" can be said to
   /// be unknown instead of finding nothing.
   pub(super) roles_known: bool,
}

/// The signed-in account, with its roles in every server Discord's cache has it
/// in.
#[expect(dead_code, reason = "called by the search box, which is not built yet")]
pub(super) async fn asker() -> Option<Me> {
   let id = STATE.with_borrow(|state| state.account)?;
   // Member rows are keyed by server and user.
   let found = sql(
      "SELECT json_extract(CAST(v AS TEXT), '$.roles') FROM members WHERE k LIKE ?".to_owned(),
      vec![format!("%:{id:020}")],
   )
   .await
   .inspect_err(|err| write(Level::Warn, &format!("reading my roles: {err:?}")));
   let roles_known = found.is_ok();
   let roles = found
      .map(|found| found.rows)
      .unwrap_or_default()
      .iter()
      .filter_map(|row| cell_text(row.first()))
      // `["1","2"]` or `[1,2]`.
      .flat_map(|list| {
         list
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|role| role.parse().ok())
            .collect::<Vec<u64>>()
      })
      .collect();
   Some(Me {
      asker: Asker { id, roles },
      roles_known,
   })
}

/// Whether matching `params` takes channel names.
pub(super) fn names_channels(params: &Params) -> bool {
   !params.channels.is_empty() || params.also.iter().any(names_channels)
}

/// The names of the channels in Discord's cache, by ID. Threads and DMs have
/// none there. A read that fails partway is an error, since a name it missed
/// would look like a channel with no messages.
pub(super) async fn channel_names() -> Result<HashMap<u64, String>, String> {
   /// The most rows the host returns at once. It drops the rest silently, and
   /// an account in many servers has more channels than that.
   const MOST: usize = 10_000;
   let mut names = HashMap::new();
   let mut after = String::new();
   loop {
      let query = format!(
         "SELECT k, json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k > ? ORDER BY k \
          LIMIT {MOST}"
      );
      let found = sql(query, vec![after])
         .await
         .map_err(|err| format!("reading channel names: {err:?}"))?
         .rows;
      names.extend(found.iter().filter_map(|row| {
         let id = cell_text(row.first())?.split_once(':')?.1.parse().ok()?;
         Some((id, cell_text(row.get(1))?))
      }));
      if found.len() < MOST {
         return Ok(names);
      }
      let Some(last) = found.last().and_then(|row| cell_text(row.first())) else {
         return Ok(names);
      };
      after = last;
   }
}
