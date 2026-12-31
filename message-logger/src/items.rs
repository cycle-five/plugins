//! How the message log draws an entry.
//!
//! Each label and each message text is drawn as a node of its own, so markdown
//! in a message cannot reach the lines around it.

use sunbird::plugin::ui::{
   Text,
   TextStyle,
};

use super::*;

/// An item for each entry. All are built before any is shown, so a failure
/// leaves the list as it was.
pub(super) fn items(entries: &[Entry]) -> Result<Vec<Node>, UiError> {
   entries.iter().map(item).collect()
}

/// The name the message's saved copy gives its author.
fn author_name(entry: &Entry) -> Option<String> {
   let author = sunbird::plugin::json::Value::parse(entry.message.as_deref()?)?.get("author")?;
   ["global_name", "username"].iter().find_map(|key| {
      author
         .get(key)
         .and_then(|name| name.text())
         .filter(|name| !name.is_empty())
   })
}

/// Who and where, what happened and when, the text, and what it was before.
fn item(entry: &Entry) -> Result<Node, UiError> {
   let item = Node::create(
      Hook::Logs.into(),
      &Component::Column(Stack {
         gap:   Space::Xs,
         align: Align::Stretch,
         wrap:  false,
      }),
   )?;
   let add = |node: Node| item.insert(&node, None);

   let name = author_name(entry).map_or_else(|| "Unknown user".to_owned(), |name| escape(&name));
   let mut heading = format!("**{name}**");
   if let Some(channel) = entry.channel {
      heading.push_str(&format!(" in <#{channel}>"));
   }
   add(message_text(&heading, entry.guild)?);

   let mut status = Vec::new();
   if entry.deleted_at.is_some() {
      status.push(if entry.silent_at.is_some() {
         "Silently deleted".to_owned()
      } else {
         "Deleted".to_owned()
      });
   }
   if entry.changes.iter().any(|change| !change.removed) {
      status.push("Edited".to_owned());
   }
   status.push(when(last_at(entry)));
   add(line(&status.join(" · "), TextStyle::Muted)?);

   if !entry.content.trim().is_empty() {
      add(message_text(&entry.content, entry.guild)?);
   }
   if !entry.attachments.is_empty() {
      let files = entry
         .attachments
         .iter()
         .map(|file| file.filename.as_str())
         .collect::<Vec<_>>();
      add(line(
         &format!("Attachments: {}", files.join(", ")),
         TextStyle::Muted,
      )?);
   }
   for change in &entry.changes {
      let at = when(change.at);
      if change.removed {
         let removed = format!("Removed attachment {} · {at}", change.text);
         add(line(&removed, TextStyle::Muted)?);
         continue;
      }
      add(line(
         &format!("Earlier version · replaced {at}"),
         TextStyle::Muted,
      )?);
      add(if change.text.trim().is_empty() {
         line("(empty)", TextStyle::Body)?
      } else {
         message_text(&change.text, entry.guild)?
      });
   }
   add(Node::create(Hook::Logs.into(), &Component::Divider)?);
   Ok(item)
}

/// A node of plain text.
pub(super) fn line(value: &str, style: TextStyle) -> Result<Node, UiError> {
   Node::create(
      Hook::Logs.into(),
      &Component::Text(Text {
         value: value.to_owned(),
         style,
         color: None,
      }),
   )
}

/// `text` as Discord draws a message, or as plain text where the client has no
/// markup.
fn message_text(text: &str, guild: Option<u64>) -> Result<Node, UiError> {
   Node::create_markup(Hook::Logs.into(), text).or_else(|_| {
      let plain = NAMES.with_borrow(|names| markup::plain(text, &InGuild { names, guild }, now()));
      line(&plain, TextStyle::Body)
   })
}
