//! A message as search sees it.

/// A Discord user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct User<'a> {
   /// The user's ID.
   pub id:           u64,
   /// The account name, such as `ada`.
   pub username:     &'a str,
   /// The name shown in place of the username, if the user set one. Not a
   /// server nickname.
   pub display_name: Option<&'a str>,
}

/// The channel a message was sent in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Channel<'a> {
   /// The channel's ID.
   pub id:   u64,
   /// The channel's name without the `#`, if the caller knows it.
   pub name: Option<&'a str>,
}

/// Who a message mentions.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mentions<'a> {
   /// The users mentioned. Include someone a reply pinged.
   pub users:    Vec<User<'a>>,
   /// The IDs of the roles mentioned.
   pub roles:    Vec<u64>,
   /// Whether it mentioned `@everyone` or `@here`, which Discord does not tell
   /// apart.
   pub everyone: bool,
}

/// Something a message carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Has {
   /// A link in the text.
   Link,
   /// An embed.
   Embed,
   /// An attached file.
   File,
   /// An image.
   Image,
   /// A video.
   Video,
   /// A sound.
   Sound,
   /// A sticker.
   Sticker,
}

/// Something that is true of a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Is {
   /// It was deleted.
   Deleted,
   /// It was edited.
   Edited,
   /// It was silently deleted: hidden by a way of deleting that is meant to go
   /// unnoticed. Such a message is [`Is::Deleted`] as well.
   Silent,
}

/// A Discord message, as far as search cares. Plain borrowed data.
///
/// Search does not work out any of this from anything else: `has` and `is` hold
/// exactly what the caller puts there. Fill in what is known and leave the rest
/// at its default. A message with no author, say, is never matched by a search
/// for an author.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Message<'a> {
   /// The message's ID. It is a snowflake, so it also says when the message was
   /// sent.
   pub id:       u64,
   /// Who sent it, if known.
   pub author:   Option<User<'a>>,
   /// Where it was sent, if known.
   pub channel:  Option<Channel<'a>>,
   /// Any text that should count in a search: its content, earlier versions of
   /// it, embed titles and so on, in any order. Words are looked for in all of
   /// them.
   pub texts:    Vec<&'a str>,
   /// Who it mentions.
   pub mentions: Mentions<'a>,
   /// What it carries. List everything that applies: an image that is also an
   /// attached file is matched by [`Has::Image`] and by [`Has::File`] only if
   /// both are here.
   pub has:      Vec<Has>,
   /// What is true of it.
   pub is:       Vec<Is>,
}
