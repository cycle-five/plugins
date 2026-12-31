//! What to look for, and whether a message is it.

use std::ops::Range;

use crate::{
   Has,
   Is,
   Mentions,
   Message,
   User,
};

/// A user or channel to look for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Name {
   /// The one with exactly this ID. Names are not looked at, so someone who
   /// puts these digits in their name is not matched. A caller that cannot tell
   /// whether typed digits are an ID or a name can ask for both.
   Id(u64),
   /// Any whose name contains this text, ignoring case. For a user, the
   /// username or the display name. An empty text matches every name, so it
   /// asks only that there is one: any known author or any mentioned user, but
   /// only a channel whose name is known.
   Text(String),
}

/// A kind of mention to look for.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Mention {
   /// A mention of a user.
   User(Name),
   /// A mention of any of these roles. With no roles it matches nothing, which
   /// is what "my roles" means for someone who has none.
   Roles(Vec<u64>),
   /// A mention of `@everyone` or `@here`.
   Everyone,
}

/// What to look for. The default is empty and matches every message.
///
/// Within one field any value may match: two names in `from` mean either of
/// them. Across fields every one must match: `from` with `has` means both. An
/// empty field asks nothing. `words` is the exception within a field: every one
/// of them must be found.
///
/// Ignoring case means comparing lowercase forms, so `été` finds `ÉTÉ`, and the
/// two small sigmas, `σ` and `ς`, count as the same letter. Accents still
/// count, and a letter such as `İ` or the Kelvin sign never counts as a plain
/// English one.
///
/// Curly quotes and apostrophes, `‘` `’` `“` `”`, count as the straight ones,
/// so `don't` finds `don’t`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Params {
   /// Who sent it.
   pub from:     Vec<Name>,
   /// The channel it was sent in.
   pub channels: Vec<Name>,
   /// Who it mentions.
   pub mentions: Vec<Mention>,
   /// What it carries.
   pub has:      Vec<Has>,
   /// What is true of it.
   pub is:       Vec<Is>,
   /// When it was sent: milliseconds since 1970 UTC, start included and end
   /// not.
   pub sent:     Vec<Range<u64>>,
   /// Words or phrases that must all appear, ignoring case. Each is found
   /// anywhere in one of the message's [`texts`](Message::texts), inside a
   /// longer word too, and they need not all be in the same one. An empty entry
   /// is found in any text, so it only rules out a message with no texts.
   pub words:    Vec<String>,
   /// Further parameters that must match as well, as added by [`Params::and`].
   pub also:     Vec<Params>,
}

impl Params {
   /// Parameters that match what matches both these and `other`.
   ///
   /// This is not the same as joining their fields: "mentions me" and "mentions
   /// ada" joined into one field would mean either, but combined with `and`
   /// mean both.
   #[must_use]
   pub fn and(mut self, other: Params) -> Params {
      self.also.push(other);
      self
   }

   /// Whether these ask nothing, and so match every message.
   #[must_use]
   pub fn is_empty(&self) -> bool {
      // Taken apart field by field so that a new field cannot be forgotten
      // here.
      let Params {
         from,
         channels,
         mentions,
         has,
         is,
         sent,
         words,
         also,
      } = self;
      from.is_empty()
         && channels.is_empty()
         && mentions.is_empty()
         && has.is_empty()
         && is.is_empty()
         && sent.is_empty()
         && words.is_empty()
         && also.iter().all(Params::is_empty)
   }

   /// Whether `message` is what these look for.
   #[must_use]
   pub fn matches(&self, message: &Message<'_>) -> bool {
      any_of(&self.from, |name| {
         message.author.is_some_and(|author| name.is_user(&author))
      }) && any_of(&self.channels, |name| {
         message
            .channel
            .is_some_and(|channel| name.is(channel.id, [channel.name, None]))
      }) && any_of(&self.mentions, |mention| mention.is_in(&message.mentions))
         && any_of(&self.has, |has| message.has.contains(has))
         && any_of(&self.is, |is| message.is.contains(is))
         && any_of(&self.sent, |range| range.contains(&sent_at(message.id)))
         && self.has_words(&message.texts)
         && self.also.iter().all(|params| params.matches(message))
   }

   /// Text every match is sure to contain, for a caller that wants to skip
   /// messages cheaply before building and matching them. Using it is optional.
   ///
   /// Each group lists alternatives. A matching message written as JSON
   /// contains at least one string from every group, ignoring the case of
   /// English letters. That holds for JSON with all of these in it, English
   /// letters and digits written as themselves:
   ///
   /// - the ID, username and display name of the author and of each mentioned
   ///   user
   /// - the ID of each mentioned role
   /// - everything in [`texts`](Message::texts)
   ///
   /// Channels need not be in it. A name or text that the caller takes from
   /// somewhere else to build a [`Message`], such as a second map, is not
   /// covered unless it is in the JSON too.
   ///
   /// Every string is a non-empty run of ASCII letters and digits, so it can be
   /// put into a search pattern without escaping, and no group is empty. No
   /// groups means this promises nothing, not that everything matches:
   /// [`Mention::Roles`] with no roles gives no group and matches nothing. A
   /// message containing the strings may still not match, so check it with
   /// [`Params::matches`].
   #[must_use]
   pub fn required(&self) -> Vec<Vec<String>> {
      // One group for each word, since all of them must be there.
      let mut groups: Vec<Vec<String>> = self
         .words
         .iter()
         .filter_map(|word| longest_run(word))
         .map(|run| vec![run])
         .collect();
      // One group for a whole field, since any of its values will do. A value
      // that promises no text (`None`) means the field as a whole promises
      // none.
      let from: Option<Vec<String>> = self.from.iter().map(Name::required).collect();
      let mentions: Option<Vec<Vec<String>>> =
         self.mentions.iter().map(Mention::required).collect();
      let fields = [from, mentions.map(|values| values.concat())];
      groups.extend(
         fields
            .into_iter()
            .flatten()
            .filter(|group| !group.is_empty()),
      );
      groups.extend(self.also.iter().flat_map(Params::required));
      groups
   }

   fn has_words(&self, texts: &[&str]) -> bool {
      if self.words.is_empty() {
         return true;
      }
      let texts: Vec<String> = texts.iter().map(|text| fold(text)).collect();
      self.words.iter().all(|word| {
         let word = fold(word);
         texts.iter().any(|text| text.contains(&word))
      })
   }
}

impl Name {
   fn is_user(&self, user: &User<'_>) -> bool {
      self.is(user.id, [Some(user.username), user.display_name])
   }

   /// Whether this means the user or channel with this ID and these names.
   fn is(&self, id: u64, names: [Option<&str>; 2]) -> bool {
      let named = |part: &str| {
         let part = fold(part);
         names
            .into_iter()
            .flatten()
            .any(|name| fold(name).contains(&part))
      };
      match self {
         Name::Id(wanted) => *wanted == id,
         Name::Text(text) => named(text),
      }
   }

   fn required(&self) -> Option<String> {
      match self {
         Name::Id(id) => Some(id.to_string()),
         Name::Text(text) => longest_run(text),
      }
   }
}

impl Mention {
   fn is_in(&self, mentions: &Mentions<'_>) -> bool {
      match self {
         Mention::User(name) => mentions.users.iter().any(|user| name.is_user(user)),
         Mention::Roles(roles) => roles.iter().any(|role| mentions.roles.contains(role)),
         Mention::Everyone => mentions.everyone,
      }
   }

   /// The strings one of which a match contains, or `None` if it need not
   /// contain any.
   fn required(&self) -> Option<Vec<String>> {
      match self {
         Mention::User(name) => name.required().map(|text| vec![text]),
         Mention::Roles(roles) => Some(roles.iter().map(u64::to_string).collect()),
         Mention::Everyone => None,
      }
   }
}

/// Whether a field is satisfied: it asks nothing, or one of its values matches.
fn any_of<T>(values: &[T], matches: impl FnMut(&T) -> bool) -> bool {
   values.is_empty() || values.iter().any(matches)
}

/// When a message was sent, in milliseconds since 1970, read from its snowflake
/// ID.
fn sent_at(id: u64) -> u64 {
   const DISCORD_EPOCH: u64 = 1_420_070_400_000;
   (id >> 22) + DISCORD_EPOCH
}

/// The form of `text` in which case does not matter, nor whether quotes are
/// curly.
///
/// A non-English character whose lowercase holds an English one (`İ`, the
/// Kelvin sign) is kept as it is. So English letters in the result come only
/// from English letters in `text`, which [`Params::required`] relies on.
fn fold(text: &str) -> String {
   let mut folded = String::with_capacity(text.len());
   for character in text.chars() {
      let character = match character {
         // Final sigma is already lowercase, but is the same letter as `σ`.
         'ς' => 'σ',
         // Phones type these for the straight ones.
         '‘' | '’' => '\'',
         '“' | '”' => '"',
         other => other,
      };
      let lower = character.to_lowercase();
      if !character.is_ascii() && lower.clone().any(|part| part.is_ascii()) {
         folded.push(character);
      } else {
         folded.extend(lower);
      }
   }
   folded
}

/// The longest run of English letters and digits in `text`, folded, if it has
/// any.
fn longest_run(text: &str) -> Option<String> {
   fold(text)
      .split(|character: char| !character.is_ascii_alphanumeric())
      .max_by_key(|run| run.len())
      .filter(|run| !run.is_empty())
      .map(str::to_owned)
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::Channel;

   const ADA: User<'static> = User {
      id:           111,
      username:     "ada_l",
      display_name: Some("Countess"),
   };
   const BOB: User<'static> = User {
      id:           222,
      username:     "bob",
      display_name: None,
   };

   fn text(name: &str) -> Name {
      Name::Text(name.to_owned())
   }

   fn words(words: &[&str]) -> Params {
      Params {
         words: words.iter().map(|&word| word.to_owned()).collect(),
         ..Params::default()
      }
   }

   fn from(names: &[Name]) -> Params {
      Params {
         from: names.to_vec(),
         ..Params::default()
      }
   }

   fn in_channel(name: Name) -> Params {
      Params {
         channels: vec![name],
         ..Params::default()
      }
   }

   fn mentioning(mentions: &[Mention]) -> Params {
      Params {
         mentions: mentions.to_vec(),
         ..Params::default()
      }
   }

   fn by(author: User<'static>) -> Message<'static> {
      Message {
         author: Some(author),
         ..Message::default()
      }
   }

   fn saying(texts: &[&'static str]) -> Message<'static> {
      Message {
         texts: texts.to_vec(),
         ..Message::default()
      }
   }

   fn pinging(users: &[User<'static>], roles: &[u64], everyone: bool) -> Message<'static> {
      Message {
         mentions: Mentions {
            users: users.to_vec(),
            roles: roles.to_vec(),
            everyone,
         },
         ..Message::default()
      }
   }

   #[test]
   fn empty_params_match_even_an_empty_message() {
      assert!(Params::default().is_empty());
      assert!(Params::default().matches(&Message::default()));
      assert!(!words(&["a"]).is_empty());
      assert!(!mentioning(&[Mention::Roles(vec![])]).is_empty());
   }

   #[test]
   fn two_names_in_from_mean_either() {
      let params = from(&[text("ada"), text("bob")]);

      assert!(params.matches(&by(ADA)));
      assert!(params.matches(&by(BOB)));
      assert!(!params.matches(&by(User {
         id:           3,
         username:     "eve",
         display_name: None,
      })));
   }

   #[test]
   fn a_name_is_part_of_the_username_or_display_name_ignoring_case() {
      assert!(from(&[text("DA_")]).matches(&by(ADA)));
      assert!(from(&[text("count")]).matches(&by(ADA)));
      assert!(!from(&[text("111")]).matches(&by(ADA)));
   }

   #[test]
   fn an_id_matches_that_id_and_not_a_name_holding_its_digits() {
      // Someone calling themselves by another user's ID is still not that user.
      let impostor = User {
         id:           3,
         username:     "u111",
         display_name: Some("111"),
      };
      let author = from(&[Name::Id(111)]);
      let mentioned = mentioning(&[Mention::User(Name::Id(111))]);

      assert!(author.matches(&by(ADA)));
      assert!(!author.matches(&by(impostor)));
      assert!(mentioned.matches(&pinging(&[ADA], &[], false)));
      assert!(!mentioned.matches(&pinging(&[impostor], &[], false)));
      assert!(!in_channel(Name::Id(9)).matches(&Message {
         channel: Some(Channel {
            id:   3,
            name: Some("room-9"),
         }),
         ..Message::default()
      }));
   }

   #[test]
   fn a_message_with_no_author_is_from_nobody() {
      assert!(!from(&[text("")]).matches(&Message::default()));
      assert!(!from(&[Name::Id(0)]).matches(&Message::default()));
   }

   #[test]
   fn a_channel_is_found_by_name_or_id() {
      let general = Message {
         channel: Some(Channel {
            id:   9,
            name: Some("General"),
         }),
         ..Message::default()
      };
      let unnamed = Message {
         channel: Some(Channel {
            id:   9,
            name: None,
         }),
         ..Message::default()
      };

      assert!(in_channel(text("gener")).matches(&general));
      assert!(in_channel(Name::Id(9)).matches(&unnamed));
      assert!(!in_channel(text("gener")).matches(&unnamed));
      assert!(!in_channel(Name::Id(9)).matches(&Message::default()));
   }

   #[test]
   fn from_and_has_must_both_match() {
      let params = Params {
         has: vec![Has::Link],
         ..from(&[text("ada")])
      };
      let link = vec![Has::Link];

      assert!(params.matches(&Message {
         has: link.clone(),
         ..by(ADA)
      }));
      assert!(!params.matches(&by(ADA)));
      assert!(!params.matches(&Message {
         has: link,
         ..by(BOB)
      }));
   }

   #[test]
   fn any_of_the_has_or_is_values_is_enough() {
      let params = Params {
         has: vec![Has::Image, Has::Video],
         is: vec![Is::Deleted, Is::Edited],
         ..Params::default()
      };
      let message = |has, is| {
         Message {
            has: vec![has],
            is: vec![is],
            ..Message::default()
         }
      };

      assert!(params.matches(&message(Has::Video, Is::Edited)));
      assert!(!params.matches(&message(Has::File, Is::Edited)));
      assert!(!params.matches(&message(Has::Video, Is::Silent)));
   }

   #[test]
   fn every_word_must_be_found_but_not_in_the_same_text() {
      let message = saying(&["dinner at nine", "dinner at eight"]);

      assert!(words(&["nine", "eight"]).matches(&message));
      assert!(words(&["at eight"]).matches(&message));
      assert!(!words(&["nine", "lunch"]).matches(&message));
      // A phrase is not pieced together from two texts.
      assert!(!words(&["nine dinner"]).matches(&message));
   }

   #[test]
   fn case_is_ignored_beyond_english() {
      assert!(words(&["été"]).matches(&saying(&["ÉTÉ"])));
      assert!(words(&["ΣΟΦ"]).matches(&saying(&["σοφ"])));
      assert!(!words(&["ete"]).matches(&saying(&["été"])));
   }

   #[test]
   fn curly_quotes_and_apostrophes_are_the_straight_ones() {
      // Phones type the curly ones.
      assert!(words(&["don't"]).matches(&saying(&["DON’T"])));
      assert!(words(&["don’t"]).matches(&saying(&["don't"])));
      assert!(words(&["'so'"]).matches(&saying(&["‘so’"])));
      assert!(words(&[r#"say "no""#]).matches(&saying(&["say “no”"])));
      assert!(from(&[text("o'hara")]).matches(&by(User {
         id:           3,
         username:     "x",
         display_name: Some("O’Hara"),
      })));
   }

   #[test]
   fn the_two_small_sigmas_are_the_same_letter() {
      // Greek writes a small sigma as ς at the end of a word and σ elsewhere.
      assert!(words(&["ΟΔΟΣ"]).matches(&saying(&["οδος"])));
      assert!(words(&["οδος"]).matches(&saying(&["ΟΔΟΣ"])));
      assert!(words(&["οδοσ"]).matches(&saying(&["οδος"])));
      assert!(from(&[text("ΟΔΟΣ")]).matches(&by(User {
         id:           3,
         username:     "οδος",
         display_name: None,
      })));
   }

   #[test]
   fn an_empty_string_asks_only_that_there_is_something() {
      assert!(words(&[""]).matches(&saying(&["a"])));
      assert!(!words(&[""]).matches(&Message::default()));
      assert!(from(&[text("")]).matches(&by(BOB)));
      assert!(mentioning(&[Mention::User(text(""))]).matches(&pinging(&[BOB], &[], false)));
      assert!(!in_channel(text("")).matches(&Message {
         channel: Some(Channel {
            id:   9,
            name: None,
         }),
         ..Message::default()
      }));
   }

   #[test]
   fn a_non_english_letter_never_counts_as_an_english_one() {
      // U+212A KELVIN SIGN and U+0130 lowercase to text holding `k` and `i`.
      assert!(!words(&["k"]).matches(&saying(&["\u{212A}"])));
      assert!(!words(&["i"]).matches(&saying(&["\u{130}"])));
      assert!(words(&["\u{212A}"]).matches(&saying(&["\u{212A}"])));
      assert!(words(&["\u{130}s"]).matches(&saying(&["\u{130}S"])));
   }

   #[test]
   fn each_kind_of_mention_looks_in_its_own_place() {
      let user = mentioning(&[Mention::User(text("ada"))]);
      let by_id = mentioning(&[Mention::User(Name::Id(111))]);
      let roles = mentioning(&[Mention::Roles(vec![5, 6])]);
      let everyone = mentioning(&[Mention::Everyone]);

      assert!(user.matches(&pinging(&[BOB, ADA], &[], false)));
      assert!(by_id.matches(&pinging(&[ADA], &[], false)));
      assert!(!by_id.matches(&pinging(&[BOB], &[111], false)));
      assert!(roles.matches(&pinging(&[], &[6], false)));
      assert!(!roles.matches(&pinging(&[], &[7], true)));
      assert!(everyone.matches(&pinging(&[], &[], true)));
      assert!(!everyone.matches(&pinging(&[ADA], &[5], false)));
      // Being the author is not being mentioned.
      assert!(!user.matches(&by(ADA)));
   }

   #[test]
   fn no_roles_means_no_match() {
      let params = mentioning(&[Mention::Roles(vec![])]);

      assert!(!params.matches(&pinging(&[ADA], &[5], true)));
   }

   #[test]
   fn and_needs_both_even_within_one_field() {
      let params =
         mentioning(&[Mention::User(Name::Id(111))]).and(mentioning(&[Mention::User(text("bob"))]));

      assert!(params.matches(&pinging(&[ADA, BOB], &[], false)));
      assert!(!params.matches(&pinging(&[ADA], &[], false)));
      assert!(!params.matches(&pinging(&[BOB], &[], false)));
   }

   #[test]
   fn and_can_be_chained_and_nothing_and_nothing_is_empty() {
      let params = words(&["a"]).and(words(&["b"])).and(words(&["c"]));

      assert!(params.matches(&saying(&["abc"])));
      assert!(!params.matches(&saying(&["ab"])));
      assert!(!params.matches(&saying(&["bc"])));
      assert!(Params::default().and(Params::default()).is_empty());
      assert!(!Params::default().and(words(&["a"])).is_empty());
   }

   #[test]
   fn a_range_includes_its_start_and_not_its_end() {
      // A snowflake holds milliseconds since the start of 2015 above its low 22
      // bits.
      const EPOCH: u64 = 1_420_070_400_000;
      let params = Params {
         sent: vec![EPOCH + 100..EPOCH + 200, EPOCH + 500..EPOCH + 501],
         ..Params::default()
      };
      let at = |ms: u64| {
         Message {
            id: ms << 22,
            ..Message::default()
         }
      };

      assert!(!params.matches(&at(99)));
      assert!(params.matches(&at(100)));
      assert!(params.matches(&Message {
         id: (199 << 22) | 0x3F_FFFF,
         ..Message::default()
      }));
      assert!(!params.matches(&at(200)));
      assert!(params.matches(&at(500)));
   }

   #[test]
   fn required_text_is_the_longest_english_run_of_each_word() {
      assert_eq!(words(&["at eight"]).required(), [["eight"]]);
      assert_eq!(words(&["été"]).required(), [["t"]]);
      assert_eq!(words(&["At", "ÉÉ", "c++ rocks"]).required(), [["at"], [
         "rocks"
      ]]);
      // The dotted I is not an English letter.
      assert_eq!(words(&["\u{130}stanbul"]).required(), [["stanbul"]]);
   }

   #[test]
   fn required_text_offers_every_alternative_or_none() {
      assert_eq!(from(&[text("ada"), Name::Id(222)]).required(), [[
         "ada", "222"
      ]]);
      assert!(from(&[text("ada"), text("é")]).required().is_empty());
      assert_eq!(mentioning(&[Mention::User(Name::Id(111))]).required(), [[
         "111"
      ]]);
      assert_eq!(mentioning(&[Mention::Roles(vec![5, 6])]).required(), [[
         "5", "6"
      ]]);
      assert!(
         mentioning(&[Mention::Roles(vec![5]), Mention::Everyone])
            .required()
            .is_empty()
      );
      assert!(mentioning(&[Mention::Roles(vec![])]).required().is_empty());
   }

   #[test]
   fn required_text_covers_both_sides_of_and() {
      let params = words(&["dinner"]).and(from(&[Name::Id(111)]));

      assert_eq!(params.required(), [["dinner"], ["111"]]);
   }

   #[test]
   fn channels_has_is_and_dates_require_no_text() {
      let params = Params {
         channels: vec![text("general"), Name::Id(9)],
         has: vec![Has::Link],
         is: vec![Is::Deleted],
         sent: vec![0..1, 5..9],
         ..Params::default()
      };

      assert!(params.required().is_empty());
   }

   /// A message as a caller might save it. Channel names are left out on
   /// purpose.
   fn as_json(message: &Message<'_>) -> String {
      let string = |value: &str| {
         let escaped = value
            .replace('\\', r"\\")
            .replace('"', r#"\""#)
            .replace('\n', r"\n");
         format!(r#""{escaped}""#)
      };
      let user = |user: &User<'_>| {
         format!(
            r#"{{"id":"{}","username":{},"global_name":{}}}"#,
            user.id,
            string(user.username),
            string(user.display_name.unwrap_or_default())
         )
      };
      let texts: Vec<String> = message.texts.iter().map(|text| string(text)).collect();
      let users: Vec<String> = message.mentions.users.iter().map(user).collect();
      let roles: Vec<String> = message
         .mentions
         .roles
         .iter()
         .map(|role| format!(r#""{role}""#))
         .collect();
      format!(
         r#"{{"id":"{}","author":{},"content":[{}],"mentions":[{}],"mention_roles":[{}]}}"#,
         message.id,
         message.author.as_ref().map(user).unwrap_or_default(),
         texts.join(","),
         users.join(","),
         roles.join(",")
      )
   }

   #[test]
   fn every_match_contains_the_required_text() {
      // Full-length IDs and unusual words, so that the JSON's own keys and
      // punctuation cannot stand in for something that is not really there.
      const QUILL: User<'static> = User {
         id:           730_519_846_275_913_648,
         username:     "quillon",
         display_name: Some("Ωmega Вера Zoë"),
      };
      const MARGE: User<'static> = User {
         id:           864_207_531_975_318_642,
         username:     "marjoram",
         display_name: None,
      };
      const COOKS: u64 = 912_384_756_192_837_465;
      const BAKERS: u64 = 578_496_123_857_496_213;
      const GARDENERS: u64 = 649_731_825_946_173_528;

      let messages = [
         by(QUILL),
         by(MARGE),
         saying(&["Turnips at EIGHT?", "brunch\nat noon"]),
         saying(&["crémeux à İstanbul, \u{212A}elvin"]),
         saying(&["zig++ forever 86420"]),
         saying(&["she said \"marmalade\" in C:\\pantry\nthen kumquat"]),
         saying(&["the gardener’s “rhubarb”"]),
         pinging(&[QUILL], &[COOKS], false),
         pinging(&[MARGE], &[BAKERS, GARDENERS], true),
      ];
      let queries = [
         words(&["eight"]),
         words(&["at noon", "turnips"]),
         words(&["brunch\nat"]),
         words(&["CRÉMEUX"]),
         words(&["İstanbul"]),
         words(&["\u{212A}ELVIN"]),
         words(&["zig++"]),
         words(&["said \"marmalade\""]),
         words(&["c:\\pantry\nthen", "kumquat"]),
         words(&["gardener's \"rhubarb\""]),
         from(&[text("QUILL")]),
         from(&[text("ωmega вера")]),
         from(&[Name::Id(MARGE.id), text("zoë")]),
         mentioning(&[Mention::User(Name::Id(QUILL.id))]),
         mentioning(&[Mention::User(text("Marj")), Mention::Roles(vec![COOKS])]),
         mentioning(&[Mention::Roles(vec![GARDENERS])]),
         mentioning(&[Mention::Everyone, Mention::User(text("quill"))]),
         words(&["forever"]).and(words(&["86420"])),
      ];
      // Everything the JSON holds when a message holds nothing.
      let nobody = User {
         id:           0,
         username:     "",
         display_name: None,
      };
      let bare = as_json(&Message {
         author: Some(nobody),
         ..pinging(&[nobody], &[], false)
      });

      for params in &queries {
         let required = params.required();
         for part in required.iter().flatten() {
            assert!(!bare.contains(part), "{part:?} is in every message's JSON");
         }
         let mut matched = false;
         for message in messages.iter().filter(|message| params.matches(message)) {
            matched = true;
            let json = as_json(message).to_ascii_lowercase();
            for group in &required {
               assert!(
                  group.iter().any(|part| json.contains(part)),
                  "{params:?} matched {json} without any of {group:?}"
               );
            }
         }
         // A query that matches nothing here would check nothing.
         assert!(matched, "{params:?} matched no message");
      }
   }
}
