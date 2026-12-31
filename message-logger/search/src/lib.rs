//! Search over Discord messages: messages and search parameters in, matching
//! messages out.
//!
//! There are two ways to say what to look for, and both give [`Params`]:
//!
//! - [`parse()`] reads terms as a person types them, such as `from:ada dinner`.
//! - A program builds [`Params`] itself, from a menu or its own command
//!   options.
//!
//! [`Params::and`] combines two, say a search box and a menu beside it. Then
//! ask about one [`Message`] with [`Params::matches`], or filter your own
//! values with [`search`], telling it how each of them reads as a message.
//!
//! Searching with typed text:
//!
//! ```
//! use message_search::{
//!    Message,
//!    parse,
//!    search,
//! };
//!
//! let messages = [
//!    Message {
//!       id: 2,
//!       texts: vec!["Dinner at eight?"],
//!       ..Message::default()
//!    },
//!    Message {
//!       id: 1,
//!       texts: vec!["lunch"],
//!       ..Message::default()
//!    },
//! ];
//!
//! // Nobody signed in, so "mentions:me" could not be used. Days are UTC ones.
//! let (params, problems) = parse(r#""at eight" mentions:me"#, None, |_| 0);
//! assert_eq!(
//!    problems[0].to_string(),
//!    "mentions:me needs a signed-in account"
//! );
//!
//! let found: Vec<u64> = search(&messages, &params, |&message| message.clone())
//!    .map(|message| message.id)
//!    .collect();
//! assert_eq!(found, [2]);
//! ```
//!
//! Building the parameters, over your own type:
//!
//! ```
//! use message_search::{
//!    Message,
//!    Name,
//!    Params,
//!    User,
//!    search,
//! };
//!
//! // However you keep messages.
//! struct Post {
//!    id:     u64,
//!    author: String,
//!    body:   String,
//! }
//!
//! let posts = [
//!    Post {
//!       id:     2,
//!       author: "ada".to_owned(),
//!       body:   "Dinner at eight?".to_owned(),
//!    },
//!    Post {
//!       id:     1,
//!       author: "bob".to_owned(),
//!       body:   "lunch".to_owned(),
//!    },
//! ];
//!
//! // From ada, and saying "dinner".
//! let params = Params {
//!    from: vec![Name::Text("ada".to_owned())],
//!    words: vec!["dinner".to_owned()],
//!    ..Params::default()
//! };
//! let found: Vec<u64> = search(&posts, &params, |post| {
//!    Message {
//!       id: post.id,
//!       author: Some(User {
//!          id:           7,
//!          username:     &post.author,
//!          display_name: None,
//!       }),
//!       texts: vec![&post.body],
//!       ..Message::default()
//!    }
//! })
//! .map(|post| post.id)
//! .collect();
//! assert_eq!(found, [2]);
//! ```
//!
//! This crate only decides what matches. Fetching, paging and ordering messages
//! are the caller's job, as is knowing who is asking and what time zone they
//! are in.

#![warn(missing_docs)]
#![forbid(unsafe_code)]

mod message;
mod params;
mod parse;

/// Compiles and runs the examples in the README.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

pub use message::{
   Channel,
   Has,
   Is,
   Mentions,
   Message,
   User,
};
pub use params::{
   Mention,
   Name,
   Params,
};
pub use parse::{
   Asker,
   Problem,
   parse,
};

/// The items that match `params`, in the order given. `read` says how an item
/// reads as a [`Message`].
///
/// Lazy: an item is taken and read only when the caller asks for the next
/// match, so taking the first 25 matches reads no further than the 25th.
///
/// `read` is given a reference to each item, and what it returns borrows from
/// the data behind the item, not from that reference. So when the items are
/// references, `read` can lend out of whatever they point to:
///
/// - A slice of [`Message`], where `read` is `|&message| message.clone()`.
/// - A slice of your own type: `|post| Message { .. }`.
/// - A map, or other pairs: `|&(key, value)| Message { .. }`. `read` may also
///   borrow from elsewhere, such as a second map holding channel names.
///
/// A closure written inside the call works as above. One stored in a variable
/// first may fail to compile for lack of a lifetime; write a function instead.
///
/// Owned items, such as from `vec.into_iter()`, work if `read` only copies out
/// of them. If it has to borrow from them, search references to them instead,
/// or filter them yourself with [`Params::matches`].
pub fn search<'a, T>(
   items: impl IntoIterator<Item = T>,
   params: &Params,
   read: impl Fn(&T) -> Message<'a>,
) -> impl Iterator<Item = T> {
   items
      .into_iter()
      .filter(move |item| params.matches(&read(item)))
}

#[cfg(test)]
mod tests {
   use std::collections::{
      BTreeMap,
      HashMap,
   };

   use super::*;

   fn saying(id: u64, text: &'static str) -> Message<'static> {
      Message {
         id,
         texts: vec![text],
         ..Message::default()
      }
   }

   fn word(word: &str) -> Params {
      Params {
         words: vec![word.to_owned()],
         ..Params::default()
      }
   }

   /// A caller's own type, which knows its channel only by ID.
   struct Note {
      id:      u64,
      channel: u64,
      body:    String,
   }

   fn note(id: u64, channel: u64, body: &str) -> Note {
      Note {
         id,
         channel,
         body: body.to_owned(),
      }
   }

   #[test]
   fn empty_params_match_everything_and_keep_the_order_given() {
      let messages = [saying(2, "b"), saying(3, "c"), saying(1, "a")];

      let found: Vec<u64> = search(&messages, &Params::default(), |&message| message.clone())
         .map(|message| message.id)
         .collect();

      assert_eq!(found, [2, 3, 1]);
   }

   #[test]
   fn search_reads_no_further_than_the_caller_takes() {
      let mut taken = 0;
      let messages = [saying(1, "no"), saying(2, "yes"), saying(3, "yes")]
         .into_iter()
         .inspect(|_| taken += 1);
      let params = word("yes");

      let first = search(messages, &params, Message::clone)
         .next()
         .map(|message| message.id);

      assert_eq!(first, Some(2));
      assert_eq!(taken, 2);
   }

   #[test]
   fn a_slice_of_the_callers_own_type_can_be_searched() {
      let notes = [note(1, 5, "milk"), note(2, 5, "eggs")];

      let found: Vec<&Note> = search(&notes, &word("eggs"), |&note| {
         Message {
            id: note.id,
            texts: vec![&note.body],
            ..Message::default()
         }
      })
      .collect();

      assert_eq!(found.len(), 1);
      assert_eq!(found[0].id, 2);
   }

   #[test]
   fn pairs_can_be_searched_with_names_kept_elsewhere() {
      let notes = BTreeMap::from([
         (10, note(1, 5, "eggs")),
         (20, note(2, 6, "eggs")),
         (30, note(3, 5, "milk")),
      ]);
      let names = HashMap::from([(5, "kitchen".to_owned()), (6, "garage".to_owned())]);
      let params = Params {
         channels: vec![Name::Text("kitch".to_owned())],
         ..word("eggs")
      };

      let found: Vec<u64> = search(&notes, &params, |&(_, note)| {
         Message {
            id: note.id,
            channel: Some(Channel {
               id:   note.channel,
               name: names.get(&note.channel).map(String::as_str),
            }),
            texts: vec![&note.body],
            ..Message::default()
         }
      })
      .map(|(&time, _)| time)
      .collect();

      assert_eq!(found, [10]);
   }

   #[test]
   fn read_can_be_a_named_function() {
      fn read<'a>(note: &&'a Note) -> Message<'a> {
         Message {
            id: note.id,
            texts: vec![&note.body],
            ..Message::default()
         }
      }
      let notes = [note(1, 5, "eggs")];

      assert_eq!(search(&notes, &word("eggs"), read).count(), 1);
   }

   #[test]
   fn owned_items_can_be_filtered_with_matches() {
      let notes = vec![note(1, 5, "milk"), note(2, 5, "eggs")];
      let params = word("eggs");

      let found: Vec<Note> = notes
         .into_iter()
         .filter(|note| {
            params.matches(&Message {
               texts: vec![&note.body],
               ..Message::default()
            })
         })
         .collect();

      assert_eq!(found.len(), 1);
      assert_eq!(found[0].id, 2);
   }
}
