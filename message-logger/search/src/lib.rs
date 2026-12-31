//! Search over Discord messages: messages and search parameters in, matching
//! messages out.
//!
//! Describe what to look for with [`Params`], and either ask it about one
//! [`Message`] with [`Params::matches`] or filter many with [`search`]. A type
//! of your own can be searched by implementing [`Searchable`].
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
//! let ada = User {
//!    id:           7,
//!    username:     "ada",
//!    display_name: Some("Ada L"),
//! };
//! let messages = [
//!    Message {
//!       id: 2,
//!       author: Some(ada),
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
//! // From ada, and saying "dinner".
//! let params = Params {
//!    from: vec![Name::Text("ada".to_owned())],
//!    words: vec!["dinner".to_owned()],
//!    ..Params::default()
//! };
//! let found: Vec<u64> = search(&messages, &params)
//!    .map(|message| message.id)
//!    .collect();
//! assert_eq!(found, [2]);
//! ```
//!
//! This crate only decides what matches. Fetching, paging and ordering messages
//! are the caller's job, as is knowing who "me" is.

#![warn(missing_docs)]
#![forbid(unsafe_code)]

mod message;
mod params;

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

/// Something that can be searched: it says how it reads as a [`Message`].
///
/// Implemented for [`Message`] itself and for references to anything
/// searchable.
pub trait Searchable {
   /// This value as a message, borrowing from it.
   fn message(&self) -> Message<'_>;
}

impl<M: Searchable + ?Sized> Searchable for &M {
   fn message(&self) -> Message<'_> {
      (**self).message()
   }
}

impl Searchable for Message<'_> {
   fn message(&self) -> Message<'_> {
      self.clone()
   }
}

/// The messages that match `params`, in the order given.
///
/// Lazy: a message is read only when the caller asks for the next match, so
/// taking the first 25 matches reads no further than the 25th.
pub fn search<'a, M: Searchable + 'a>(
   messages: impl IntoIterator<Item = M> + 'a,
   params: &'a Params,
) -> impl Iterator<Item = M> + 'a {
   messages
      .into_iter()
      .filter(move |message| params.matches(&message.message()))
}

#[cfg(test)]
mod tests {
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

   #[test]
   fn empty_params_match_everything_and_keep_the_order_given() {
      let messages = [saying(2, "b"), saying(3, "c"), saying(1, "a")];

      let found: Vec<u64> = search(&messages, &Params::default())
         .map(|message| message.id)
         .collect();

      assert_eq!(found, [2, 3, 1]);
   }

   #[test]
   fn search_reads_no_further_than_the_caller_takes() {
      let mut read = 0;
      let messages = [saying(1, "no"), saying(2, "yes"), saying(3, "yes")]
         .into_iter()
         .inspect(|_| read += 1);
      let params = word("yes");

      let first = search(messages, &params).next().map(|message| message.id);

      assert_eq!(first, Some(2));
      assert_eq!(read, 2);
   }

   #[test]
   fn a_type_of_the_callers_own_can_be_searched() {
      struct Note(u64, String);
      impl Searchable for Note {
         fn message(&self) -> Message<'_> {
            Message {
               id: self.0,
               texts: vec![&self.1],
               ..Message::default()
            }
         }
      }
      let notes = vec![Note(1, "milk".to_owned()), Note(2, "eggs".to_owned())];
      let params = word("eggs");

      // By value, so the caller gets its own values back.
      let found: Vec<Note> = search(notes, &params).collect();

      assert_eq!(found.len(), 1);
      assert_eq!(found[0].0, 2);
   }
}
