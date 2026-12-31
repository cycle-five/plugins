//! Search terms as a person types them.

use std::ops::Range;

use crate::{
   Has,
   Is,
   Mention,
   Name,
   Params,
};

/// Who is asking, for "me" and "my roles".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Asker {
   /// Their user ID.
   pub id:    u64,
   /// The IDs of the roles they have, or `None` if the caller does not know
   /// them, which is not the same as having none. Pass every one that should
   /// count as "my roles".
   pub roles: Option<Vec<u64>>,
}

/// A search term that could not be used, and so was left out of the search.
///
/// Its `Display` form is a short note meant to be shown to whoever typed the
/// term. It names the term but never repeats what was typed after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Problem {
   /// `before:` was given something that is not a date.
   BadBefore,
   /// `after:` was given something that is not a date.
   BadAfter,
   /// `during:` was given something that is not a date.
   BadDuring,
   /// `has:` was given something that cannot be searched for.
   UnknownHas,
   /// `is:` was given something that cannot be searched for.
   UnknownIs,
   /// `from:me` without an [`Asker`].
   FromMeNeedsAsker,
   /// `mentions:me` without an [`Asker`].
   MeNeedsAsker,
   /// `mentions:roles` without an [`Asker`].
   RolesNeedAsker,
   /// `mentions:roles` with an [`Asker`] whose roles are not known.
   RolesUnknown,
}

impl std::fmt::Display for Problem {
   fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
      formatter.write_str(match self {
         Problem::BadBefore => "before: needs a date like 2026-12-25",
         Problem::BadAfter => "after: needs a date like 2026-12-25",
         Problem::BadDuring => "during: needs a date like 2026-12-25",
         Problem::UnknownHas => "has: can be link, embed, file, image, video, sound or sticker",
         Problem::UnknownIs => "is: can be deleted, edited or silent",
         Problem::FromMeNeedsAsker => "from:me needs a signed-in account",
         Problem::MeNeedsAsker => "mentions:me needs a signed-in account",
         Problem::RolesNeedAsker => "mentions:roles needs a signed-in account",
         Problem::RolesUnknown => "Your roles could not be read",
      })
   }
}

/// Reads search terms as typed, in the style of Discord's own search, into
/// [`Params`]. Also returns a [`Problem`] for each kind of thing it could not
/// use, in the order typed. The rest of the text is searched for all the same.
///
/// | Typed | Looks for |
/// |---|---|
/// | `dinner` | The word, anywhere in the text |
/// | `"at eight"` | The exact phrase |
/// | `from:ada` | An author whose username or display name contains it |
/// | `from:me` | The asker's own messages |
/// | `in:general` | A channel whose name contains it |
/// | `mentions:ada` | A mention of someone by name |
/// | `mentions:me`, `mentions:roles` | A mention of the asker, or of any of their roles |
/// | `mentions:everyone`, `mentions:here` | A mention of `@everyone` or `@here` |
/// | `has:link` | `link`, `embed`, `file`, `image`, `video`, `sound` or `sticker`, or plurals |
/// | `is:deleted` | `deleted`, `edited` or `silent` |
/// | `before:2026-12-25` | Sent before that day began |
/// | `after:2026-12-25` | Sent after that day ended |
/// | `during:2026-12-25` | Sent on that day |
///
/// Different terms must all match. The same term twice means either, as in
/// `from:ada from:bob`, except that every word and every date term must hold.
///
/// - Terms are separated by spaces. Term names and the fixed words after them
///   ignore case.
/// - A value goes after the colon, in quotes if it has spaces: `from:"Ada L"`.
///   Spaces may come between, as in `from: ada`, unless what follows is another
///   term. A term with no value yet is ignored.
/// - Quotes start a phrase only at the start of a term or right after its
///   colon, so the one in `5"` is text. An unclosed quote runs to the end.
///   Curly quotes `“` `”` count as `"`. Single quotes are text.
/// - `from:`, `in:` and `mentions:` drop one leading `@` or `#`, so
///   `in:#general` is `in:general`, and `in:#"off topic"` is `in:"off topic"`.
///   Inside quotes it stays: `from:"@ada"` looks for a name containing `@ada`.
/// - Text right after a closing quote starts a new term, with or without a
///   space between them.
/// - Anything else is a word as typed, such as `note:this`, a web address, or a
///   quoted `"from:ada"`.
/// - `from:"me"` and `mentions:"me"` are someone whose name contains "me", and
///   likewise for `roles`, `everyone` and `here` after `mentions:`.
/// - For `from:`, `in:` and `mentions:`, a number may be an ID or a name of
///   digits, so both are looked for. A pasted mention such as `<@1>` or `<#1>`
///   is only the ID, and `mentions:<@&1>` is a role.
///
/// `asker` is who "me" and "my roles" are. `offset` gives the local time zone
/// as seconds east of UTC in effect at a time, which is in milliseconds since
/// 1970 UTC. It decides where days begin and end, and is assumed to change at
/// most once in about two days, as real time zones do. For UTC itself pass
/// `|_| 0`.
#[must_use]
pub fn parse(
   text: &str,
   asker: Option<&Asker>,
   offset: impl Fn(u64) -> i64,
) -> (Params, Vec<Problem>) {
   let mut params = Params::default();
   let mut problems = Vec::new();
   // What every date term so far allows.
   let mut sent: Option<Range<u64>> = None;

   let mut rest = text.trim_start();
   while !rest.is_empty() {
      let (term, after_name) = match split_term(rest) {
         Some((term, after_colon)) => (Some(term), after_colon),
         None => (None, rest),
      };
      let after_name = match term {
         Some(_) => {
            let value = after_name.trim_start();
            // Then this term has no value, and the next one stands by itself.
            if split_term(value).is_some() {
               rest = value;
               continue;
            }
            value
         },
         None => after_name,
      };
      // `from:@"Ada L"` is `from:"Ada L"`: the sign goes with the quotes, as it
      // does without them.
      let after_name = match term {
         Some(Term::From | Term::In | Term::Mentions) => {
            after_name
               .strip_prefix(['@', '#'])
               .filter(|quote| quote.starts_with(QUOTES))
               .unwrap_or(after_name)
         },
         _ => after_name,
      };
      let (value, quoted, after_value) = split_value(after_name);
      rest = after_value.trim_start();
      // People write `in:#general` and `from:@ada` as Discord shows them, but
      // names carry neither sign. Quotes keep it, for a name that does.
      let value = match term {
         Some(Term::From | Term::In | Term::Mentions) if !quoted => {
            value.strip_prefix(['@', '#']).unwrap_or(value)
         },
         _ => value,
      };
      // Nothing typed yet, or an empty phrase. Skipping it here also keeps
      // empty strings, which would match anything, out of the params.
      if value.is_empty() {
         continue;
      }

      let problem = match term {
         None => {
            params.words.push(value.to_owned());
            None
         },
         Some(Term::From) => {
            match authors(value, quoted, asker) {
               Ok(wanted) => {
                  params.from.extend(wanted);
                  None
               },
               Err(problem) => Some(problem),
            }
         },
         Some(Term::In) => {
            params.channels.extend(names(value));
            None
         },
         Some(Term::Mentions) => {
            match mentions(value, quoted, asker) {
               Ok(wanted) => {
                  params.mentions.extend(wanted);
                  None
               },
               Err(problem) => Some(problem),
            }
         },
         Some(Term::Has) => {
            match has(value) {
               Some(has) => {
                  params.has.push(has);
                  None
               },
               None => Some(Problem::UnknownHas),
            }
         },
         Some(Term::Is) => {
            match is(value) {
               Some(is) => {
                  params.is.push(is);
                  None
               },
               None => Some(Problem::UnknownIs),
            }
         },
         Some(Term::Before) => {
            match day(value, &offset) {
               Some(day) => {
                  narrow(&mut sent, 0..day.start);
                  None
               },
               None => Some(Problem::BadBefore),
            }
         },
         Some(Term::After) => {
            match day(value, &offset) {
               Some(day) => {
                  narrow(&mut sent, day.end..u64::MAX);
                  None
               },
               None => Some(Problem::BadAfter),
            }
         },
         Some(Term::During) => {
            match day(value, &offset) {
               Some(day) => {
                  narrow(&mut sent, day);
                  None
               },
               None => Some(Problem::BadDuring),
            }
         },
      };
      if let Some(problem) = problem
         && !problems.contains(&problem)
      {
         problems.push(problem);
      }
   }

   params.sent.extend(sent);
   (params, problems)
}

#[derive(Clone, Copy)]
enum Term {
   From,
   In,
   Mentions,
   Has,
   Is,
   Before,
   After,
   During,
}

/// Splits a known term name and its colon off the start of `text`.
fn split_term(text: &str) -> Option<(Term, &str)> {
   const TERMS: [(&str, Term); 8] = [
      ("from:", Term::From),
      ("in:", Term::In),
      ("mentions:", Term::Mentions),
      ("has:", Term::Has),
      ("is:", Term::Is),
      ("before:", Term::Before),
      ("after:", Term::After),
      ("during:", Term::During),
   ];
   TERMS.iter().find_map(|&(name, term)| {
      // `get` gives nothing, rather than panicking, if the length falls inside
      // a character.
      let start = text.get(..name.len())?;
      start
         .eq_ignore_ascii_case(name)
         .then(|| (term, &text[name.len()..]))
   })
}

/// What opens and closes a quote. Phones type curly ones, and do not always
/// pair them up properly.
const QUOTES: [char; 3] = ['"', '“', '”'];

/// Splits one value off the start of `text`: what is between quotes, or else
/// everything up to the next space. Returns the value, whether it was quoted,
/// and what follows it.
fn split_value(text: &str) -> (&str, bool, &str) {
   match text.strip_prefix(QUOTES) {
      Some(inside) => {
         let (value, rest) = inside.split_once(QUOTES).unwrap_or((inside, ""));
         (value, true, rest)
      },
      None => {
         let end = text.find(char::is_whitespace).unwrap_or(text.len());
         let (value, rest) = text.split_at(end);
         (value, false, rest)
      },
   }
}

/// `value` as an ID, if it is digits and nothing else.
fn id(value: &str) -> Option<u64> {
   // `parse` alone would also take a leading `+`.
   value
      .bytes()
      .all(|byte| byte.is_ascii_digit())
      .then(|| value.parse().ok())
      .flatten()
}

/// The ID in a pasted mention that starts with `open`, such as `<@1>`.
fn pasted(value: &str, open: &str) -> Option<u64> {
   id(value.strip_prefix(open)?.strip_suffix('>')?)
}

/// The users or channels `value` may mean.
fn names(value: &str) -> Vec<Name> {
   let mention = ["<@!", "<@", "<#"]
      .iter()
      .find_map(|open| pasted(value, open));
   if let Some(id) = mention {
      return vec![Name::Id(id)];
   }
   let text = Name::Text(value.to_owned());
   match id(value) {
      Some(id) => vec![Name::Id(id), text],
      None => vec![text],
   }
}

fn authors(value: &str, quoted: bool, asker: Option<&Asker>) -> Result<Vec<Name>, Problem> {
   // Quoting it asks for a person of that name instead.
   if !quoted && value.eq_ignore_ascii_case("me") {
      let asker = asker.ok_or(Problem::FromMeNeedsAsker)?;
      return Ok(vec![Name::Id(asker.id)]);
   }
   Ok(names(value))
}

fn mentions(value: &str, quoted: bool, asker: Option<&Asker>) -> Result<Vec<Mention>, Problem> {
   // Quoting one of these words asks for a person of that name instead.
   if !quoted {
      match value.to_ascii_lowercase().as_str() {
         "me" => {
            let asker = asker.ok_or(Problem::MeNeedsAsker)?;
            return Ok(vec![Mention::User(Name::Id(asker.id))]);
         },
         "roles" => {
            let asker = asker.ok_or(Problem::RolesNeedAsker)?;
            let roles = asker.roles.clone().ok_or(Problem::RolesUnknown)?;
            return Ok(vec![Mention::Roles(roles)]);
         },
         "everyone" | "here" => return Ok(vec![Mention::Everyone]),
         _ => {},
      }
   }
   if let Some(role) = pasted(value, "<@&") {
      return Ok(vec![Mention::Roles(vec![role])]);
   }
   Ok(names(value).into_iter().map(Mention::User).collect())
}

fn has(value: &str) -> Option<Has> {
   let value = value.to_ascii_lowercase();
   Some(match value.strip_suffix('s').unwrap_or(&value) {
      "link" => Has::Link,
      "embed" => Has::Embed,
      "file" => Has::File,
      "image" => Has::Image,
      "video" => Has::Video,
      "sound" => Has::Sound,
      "sticker" => Has::Sticker,
      _ => return None,
   })
}

fn is(value: &str) -> Option<Is> {
   Some(match value.to_ascii_lowercase().as_str() {
      "deleted" => Is::Deleted,
      "edited" => Is::Edited,
      "silent" => Is::Silent,
      _ => return None,
   })
}

/// Keeps only the times that are in `allowed` as well. If there are none, the
/// range is left empty, which matches nothing.
fn narrow(sent: &mut Option<Range<u64>>, allowed: Range<u64>) {
   let sent = sent.get_or_insert(0..u64::MAX);
   sent.start = sent.start.max(allowed.start);
   sent.end = sent.end.min(allowed.end).max(sent.start);
}

/// The local day `date` names, as `YYYY-MM-DD`, in milliseconds since 1970 UTC.
fn day(date: &str, offset: &impl Fn(u64) -> i64) -> Option<Range<u64>> {
   let number = days_since_1970(date)?;
   Some(start_of_day(number, offset)..start_of_day(number + 1, offset))
}

fn days_since_1970(date: &str) -> Option<i64> {
   let mut parts = date.split('-');
   let mut part = |digits: usize| {
      parts
         .next()
         .filter(|part| part.len() == digits)
         .and_then(id)
   };
   let (year, month, day) = (part(4)?, part(2)?, part(2)?);
   if parts.next().is_some() || year < 1970 {
      return None;
   }

   let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
   let lengths = [
      31,
      if leap { 29 } else { 28 },
      31,
      30,
      31,
      30,
      31,
      31,
      30,
      31,
      30,
      31,
   ];
   let earlier_months = usize::try_from(month.checked_sub(1)?).ok()?;
   if day == 0 || day > *lengths.get(earlier_months)? {
      return None;
   }
   let leap_years_before = |year: u64| (year - 1) / 4 - (year - 1) / 100 + (year - 1) / 400;
   let days = (year - 1970) * 365 + leap_years_before(year) - leap_years_before(1970)
      + lengths[..earlier_months].iter().sum::<u64>()
      + day
      - 1;
   i64::try_from(days).ok()
}

/// When the local day `number` days after 1 January 1970 starts, in
/// milliseconds since 1970 UTC.
///
/// That is the instant whose local time is 00:00, but the offset there is not
/// known until the instant is. So this tries the offsets in effect a day either
/// side, which covers a change of clocks near midnight (no zone changes twice
/// that close together):
///
/// - Usually the two are equal and give the answer directly.
/// - If the clocks went back so that 00:00 came twice, both work, and the day
///   starts at the first.
/// - If the clocks jumped over 00:00, neither works, and the day starts at the
///   jump, which is searched for between the two.
fn start_of_day(number: i64, offset: &impl Fn(u64) -> i64) -> u64 {
   const DAY: i64 = 86_400_000;
   // No real offset is as much as a day. Holding it to that keeps the sums here
   // from overflowing whatever the caller returns.
   let offset_at = |at: i64| offset(at.max(0).unsigned_abs()).clamp(-86_400, 86_400) * 1000;
   let local_time = |at: i64| at + offset_at(at);
   // 00:00 on the local clock, counted as if it were UTC.
   let midnight = number * DAY;

   let day_before = offset_at(midnight - DAY);
   let day_after = offset_at(midnight + DAY);
   let mut early = midnight - day_before.max(day_after);
   let mut late = midnight - day_before.min(day_after);
   let start = if local_time(early) == midnight {
      early
   } else if local_time(late) == midnight {
      late
   } else {
      // The first instant at which the local clock has reached midnight.
      while early < late {
         let middle = early + (late - early) / 2;
         if local_time(middle) < midnight {
            early = middle + 1;
         } else {
            late = middle;
         }
      }
      late
   };
   // East of UTC, 1970 began before time 0.
   start.max(0).unsigned_abs()
}

#[cfg(test)]
// `sent` is a list of ranges, and here it often holds just one.
#[allow(clippy::single_range_in_vec_init)]
mod tests {
   use super::*;
   use crate::{
      Channel,
      Has,
      Is,
      Mention,
      Mentions,
      Message,
      Name,
      User,
      search,
   };

   const HOUR: u64 = 3_600_000;
   const DEC_24: u64 = 1_798_070_400_000;
   const DEC_25: u64 = 1_798_156_800_000;
   const DEC_26: u64 = 1_798_243_200_000;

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
   /// Someone whose name is all digits, and someone called "me".
   const DIGITS: User<'static> = User {
      id:           333,
      username:     "404",
      display_name: None,
   };
   const ME: User<'static> = User {
      id:           444,
      username:     "me",
      display_name: None,
   };

   /// The ID of message number `n`, sent at `ms`.
   fn sent(ms: u64, n: u64) -> u64 {
      (ms - 1_420_070_400_000) << 22 | n
   }

   /// Three messages, numbered 1 to 3, sent at noon UTC on 24, 25 and 26
   /// December 2026.
   fn log() -> [Message<'static>; 3] {
      [
         Message {
            id:       sent(DEC_24 + 12 * HOUR, 1),
            author:   Some(ADA),
            channel:  Some(Channel {
               id:   9,
               name: Some("general"),
            }),
            texts:    vec!["Dinner at eight? https://x.y note:this", "from:ada"],
            mentions: Mentions {
               users:    vec![BOB],
               roles:    vec![],
               everyone: false,
            },
            has:      vec![Has::Link],
            is:       vec![Is::Edited],
         },
         Message {
            id:       sent(DEC_25 + 12 * HOUR, 2),
            author:   Some(BOB),
            channel:  Some(Channel {
               id:   10,
               name: Some("off topic"),
            }),
            texts:    vec!["eight o'clock, not at dinner", r"100% of a_b C:\ 🎉é"],
            mentions: Mentions {
               users:    vec![ADA, ME],
               roles:    vec![5],
               everyone: false,
            },
            has:      vec![Has::Image, Has::File],
            is:       vec![Is::Deleted],
         },
         Message {
            id:       sent(DEC_26 + 12 * HOUR, 3),
            author:   Some(DIGITS),
            channel:  Some(Channel {
               id:   404,
               name: Some("404-room"),
            }),
            texts:    vec![r#"5" nails"#],
            mentions: Mentions {
               users:    vec![],
               roles:    vec![6],
               everyone: true,
            },
            has:      vec![Has::Embed, Has::Video, Has::Sound, Has::Sticker],
            is:       vec![Is::Silent],
         },
      ]
   }

   fn utc(_: u64) -> i64 {
      0
   }

   /// Ada, who has role 5.
   fn ada() -> Asker {
      Asker {
         id:    111,
         roles: Some(vec![5]),
      }
   }

   /// The numbers of the messages that `text`, typed by `asker` in UTC, finds.
   fn found_by(text: &str, asker: Option<&Asker>) -> Vec<u64> {
      let (params, problems) = parse(text, asker, utc);
      assert_eq!(problems, [], "{text:?}");
      search(log(), &params, Message::clone)
         .map(|message| message.id & 0x3F_FFFF)
         .collect()
   }

   fn found(text: &str) -> Vec<u64> {
      found_by(text, Some(&ada()))
   }

   fn problems(text: &str) -> Vec<String> {
      let (_, problems) = parse(text, None, utc);
      problems.iter().map(Problem::to_string).collect()
   }

   fn params(text: &str) -> Params {
      parse(text, Some(&ada()), utc).0
   }

   #[test]
   fn nothing_typed_finds_everything() {
      assert_eq!(found(""), [1, 2, 3]);
      assert_eq!(found(" \t\n "), [1, 2, 3]);
      assert!(params("  ").is_empty());
   }

   #[test]
   fn words_must_all_appear() {
      assert_eq!(found("dinner eight"), [1, 2]);
      assert_eq!(found("dinner\tnails"), []);
      assert_eq!(params(" Dinner  eight ").words, ["Dinner", "eight"]);
   }

   #[test]
   fn a_quoted_phrase_is_one_entry() {
      assert_eq!(found(r#""at eight""#), [1]);
      assert_eq!(params(r#""at  eight" x"#).words, ["at  eight", "x"]);
   }

   #[test]
   fn an_unclosed_quote_runs_to_the_end() {
      assert_eq!(params(r#"x "at eight from:bob "#).words, [
         "x",
         "at eight from:bob "
      ]);
      assert!(params(r#"from:"Ada L"#).from == [Name::Text("Ada L".to_owned())]);
   }

   #[test]
   fn a_quote_inside_a_word_is_text_and_text_after_a_closing_quote_is_new() {
      assert_eq!(found(r#"5""#), [3]);
      assert_eq!(params(r#"5" a"b c""#).words, [r#"5""#, r#"a"b"#, r#"c""#]);
      assert_eq!(params(r#""a b"c"d""#).words, ["a b", r#"c"d""#]);
      assert_eq!(params(r#""a""b""#).words, ["a", "b"]);
      let split = params(r#"from:"ada"dinner"#);
      assert_eq!(split.from, [Name::Text("ada".to_owned())]);
      assert_eq!(split.words, ["dinner"]);
   }

   #[test]
   fn a_quoted_term_is_text() {
      assert_eq!(found(r#""from:ada""#), [1]);
      assert!(params(r#""from:ada""#).from.is_empty());
   }

   #[test]
   fn an_unknown_term_is_a_word_as_typed() {
      assert_eq!(found("note:this"), [1]);
      assert_eq!(found("https://x.y"), [1]);
      assert_eq!(params("Frm:ada :x in-:y").words, ["Frm:ada", ":x", "in-:y"]);
   }

   #[test]
   fn an_empty_value_is_ignored_while_the_user_is_still_typing() {
      for text in [
         "from:",
         "in:",
         "mentions:",
         "has:",
         "is:",
         "before:",
         "after:",
         "during:",
         r#"from:"""#,
         r#"has:""#,
         r#""""#,
         r#"""#,
         "from: ",
         "has:   ",
         "from: in: has:",
         r#"from: """#,
      ] {
         assert_eq!(
            parse(text, None, utc),
            (Params::default(), vec![]),
            "{text:?}"
         );
      }
   }

   #[test]
   fn a_term_takes_the_next_token_after_spaces() {
      for (spaced, joined) in [
         ("from: ada", "from:ada"),
         ("in:   general", "in:general"),
         ("mentions: \t bob", "mentions:bob"),
         ("mentions: me", "mentions:me"),
         ("has: link", "has:link"),
         ("is: deleted", "is:deleted"),
         ("before: 2026-12-25", "before:2026-12-25"),
         ("after: 2026-12-25", "after:2026-12-25"),
         ("during: 2026-12-25", "during:2026-12-25"),
         (r#"from: "Ada L""#, r#"from:"Ada L""#),
         (r#"from: @"Ada L""#, r#"from:"Ada L""#),
         ("from: @ada dinner", "from:ada dinner"),
         ("from:\u{A0}ada", "from:ada"),
      ] {
         assert_eq!(params(spaced), params(joined), "{spaced:?}");
      }
      // Only the next token.
      assert_eq!(params("from: ada l").words, ["l"]);
      assert_eq!(self::params("from :ada").words, ["from", ":ada"]);
   }

   #[test]
   fn a_term_followed_by_another_term_has_no_value() {
      for (text, joined) in [
         ("from: in:general", "in:general"),
         ("has: IS: deleted", "is:deleted"),
         ("in: from: ada", "from:ada"),
         ("from: before:x", "before:x"),
      ] {
         assert_eq!(parse(text, None, utc), parse(joined, None, utc), "{text:?}");
      }
      // Quoted, it is text, and so can be a value.
      assert_eq!(params(r#"from: "in:x""#).from, [Name::Text(
         "in:x".to_owned()
      )]);
   }

   #[test]
   fn from_me_is_the_asker_alone() {
      for text in ["from:me", "from:ME", "from:@me", "from: me"] {
         assert_eq!(params(text).from, [Name::Id(111)], "{text}");
      }
      assert_eq!(found("from:me"), [1]);
      assert_eq!(problems("from:me hi from:@me"), [
         "from:me needs a signed-in account"
      ]);
      let (without, _) = parse("from:me hi", None, utc);
      assert!(without.from.is_empty());
      assert_eq!(without.words, ["hi"]);
      // Quoted, it is a name.
      for text in [r#"from:"me""#, r#"from:@"me""#] {
         assert_eq!(params(text).from, [Name::Text("me".to_owned())], "{text}");
      }
      assert_eq!(found(r#"from:"me""#), []);
   }

   #[test]
   fn from_is_a_username_display_name_or_id() {
      assert_eq!(found("from:ADA"), [1]);
      assert_eq!(found("From:count"), [1]);
      assert_eq!(found("FROM:222"), [2]);
      assert_eq!(found(r#"from:"Count""#), [1]);
      assert_eq!(found("from:ada from:bob"), [1, 2]);
      assert_eq!(found("from:ada dinner from:bob at"), [1, 2]);
   }

   #[test]
   fn in_is_a_channel_name_or_id() {
      assert_eq!(found("in:gene"), [1]);
      assert_eq!(found("IN:10"), [2]);
      assert_eq!(found(r#"in:"off topic""#), [2]);
   }

   #[test]
   fn a_typed_number_is_an_id_or_a_name_of_digits() {
      let both = [Name::Id(404), Name::Text("404".to_owned())];
      assert_eq!(params("from:404").from, both);
      assert_eq!(params("in:404").channels, both);
      assert_eq!(params("mentions:404").mentions, both.map(Mention::User));
      assert_eq!(found("from:404"), [3]);
      // Not digits alone, or too big for an ID, is only a name.
      for text in ["+404", "99999999999999999999"] {
         assert_eq!(params(&format!("from:{text}")).from, [Name::Text(
            text.to_owned()
         )]);
      }
   }

   #[test]
   fn a_pasted_mention_is_the_id_alone() {
      for value in ["<@111>", "<@!111>", "<#111>"] {
         let id = [Name::Id(111)];
         assert_eq!(params(&format!("from:{value}")).from, id, "{value}");
         assert_eq!(params(&format!("in:{value}")).channels, id, "{value}");
         assert_eq!(params(&format!("mentions:{value}")).mentions, [
            Mention::User(Name::Id(111))
         ]);
      }
      for value in ["<@>", "<@x>", "<@111", "<@&>"] {
         assert_eq!(params(&format!("from:{value}")).from, [Name::Text(
            value.to_owned()
         )]);
      }
      assert_eq!(found("mentions:<@111>"), [2]);
      assert_eq!(params("<@111>").words, ["<@111>"]);
   }

   #[test]
   fn mentions_a_name_or_a_pasted_role() {
      assert_eq!(found("mentions:count"), [2]);
      assert_eq!(found("mentions:bob mentions:ada"), [1, 2]);
      assert_eq!(params("mentions:<@&6>").mentions, [Mention::Roles(vec![6])]);
      assert_eq!(found("mentions:<@&6>"), [3]);
   }

   #[test]
   fn mentions_me_and_my_roles() {
      assert_eq!(params("mentions:me").mentions, [Mention::User(Name::Id(
         111
      ))]);
      assert_eq!(found("mentions:ME"), [2]);
      assert_eq!(found("mentions:roles"), [2]);
      assert_eq!(found("mentions:everyone"), [3]);
      assert_eq!(found("mentions:Here"), [3]);
   }

   #[test]
   fn a_quoted_me_roles_everyone_or_here_is_a_name() {
      assert_eq!(found(r#"mentions:"me""#), [2]);
      for name in ["me", "roles", "everyone", "here"] {
         assert_eq!(params(&format!(r#"mentions:"{name}""#)).mentions, [
            Mention::User(Name::Text(name.to_owned()))
         ]);
      }
   }

   #[test]
   fn without_an_asker_me_and_roles_are_problems_and_the_rest_is_searched() {
      assert_eq!(problems("mentions:me hi"), [
         "mentions:me needs a signed-in account"
      ]);
      assert_eq!(parse("mentions:me hi", None, utc).0.words, ["hi"]);
      assert!(parse("mentions:me hi", None, utc).0.mentions.is_empty());
      assert_eq!(problems("mentions:roles"), [
         "mentions:roles needs a signed-in account"
      ]);
      assert_eq!(problems("mentions:everyone mentions:ada"), [""; 0]);
   }

   #[test]
   fn an_asker_with_no_roles_has_my_roles_and_they_match_nothing() {
      let asker = Asker {
         id:    111,
         roles: Some(vec![]),
      };
      assert_eq!(found_by("mentions:roles", Some(&asker)), []);
   }

   #[test]
   fn roles_that_are_not_known_are_a_problem_and_the_rest_is_searched() {
      let asker = Asker {
         id:    111,
         roles: None,
      };
      let (params, problems) = parse("mentions:roles hi from:me", Some(&asker), utc);

      assert_eq!(problems, [Problem::RolesUnknown]);
      assert_eq!(problems[0].to_string(), "Your roles could not be read");
      assert!(params.mentions.is_empty());
      assert_eq!(params.words, ["hi"]);
      assert_eq!(params.from, [Name::Id(111)]);
      // Only asking for them needs them.
      assert_eq!(parse("mentions:me", Some(&asker), utc).1, []);
   }

   #[test]
   fn has_takes_each_kind_and_its_plural() {
      for (word, has, numbers) in [
         ("link", Has::Link, 1),
         ("embed", Has::Embed, 3),
         ("file", Has::File, 2),
         ("image", Has::Image, 2),
         ("video", Has::Video, 3),
         ("sound", Has::Sound, 3),
         ("sticker", Has::Sticker, 3),
      ] {
         for text in [
            format!("has:{word}"),
            format!("HAS:{}S", word.to_uppercase()),
            format!(r#"has:"{word}""#),
         ] {
            assert_eq!(params(&text).has, [has], "{text}");
            assert_eq!(found(&text), [numbers], "{text}");
         }
      }
      assert_eq!(found("has:link has:sticker"), [1, 3]);
   }

   #[test]
   fn is_takes_deleted_edited_and_silent() {
      assert_eq!(found("is:deleted"), [2]);
      assert_eq!(found("Is:Edited"), [1]);
      assert_eq!(found(r#"is:"silent""#), [3]);
      assert_eq!(found("is:deleted is:silent"), [2, 3]);
   }

   #[test]
   fn a_value_a_term_cannot_use_is_named_and_left_out() {
      for (text, problem) in [
         ("before:x", "before: needs a date like 2026-12-25"),
         ("after:x", "after: needs a date like 2026-12-25"),
         ("during:x", "during: needs a date like 2026-12-25"),
         (
            "has:cats",
            "has: can be link, embed, file, image, video, sound or sticker",
         ),
         ("is:pinned", "is: can be deleted, edited or silent"),
      ] {
         assert_eq!(problems(text), [problem]);
         assert_eq!(parse(text, None, utc).0, Params::default(), "{text}");
      }
   }

   #[test]
   fn each_problem_is_reported_once_in_the_order_typed() {
      assert_eq!(problems("is:x before:y has:z before:w is:v"), [
         "is: can be deleted, edited or silent",
         "before: needs a date like 2026-12-25",
         "has: can be link, embed, file, image, video, sound or sticker",
      ]);
   }

   #[test]
   fn a_date_is_year_month_and_day_from_1970_on() {
      for date in [
         "2026-02-30",
         "2026-02-29",
         "2100-02-29",
         "2026-04-31",
         "2026-13-01",
         "2026-00-10",
         "2026-12-00",
         "1969-12-31",
         "26-12-25",
         "2026-1-5",
         "2026/12/25",
         "2026-12-25-01",
         "+026-12-25",
         "2026-+1-25",
         "２０２６-12-25",
         "yesterday",
      ] {
         assert_eq!(
            problems(&format!("during:{date}")),
            ["during: needs a date like 2026-12-25"],
            "{date}"
         );
      }
      for date in [
         "1970-01-01",
         "2000-02-29",
         "2024-02-29",
         "9999-12-31",
         r#""2026-12-25""#,
      ] {
         assert_eq!(problems(&format!("during:{date}")), [""; 0], "{date}");
      }
      assert_eq!(params("during:1970-01-01").sent, [0..24 * HOUR]);
      assert_eq!(params("during:2024-02-29").sent, [
         1_709_164_800_000..1_709_251_200_000
      ]);
      assert_eq!(params("after:2028-02-29").sent, [
         1_835_481_600_000..u64::MAX
      ]);
   }

   #[test]
   fn before_during_and_after_a_day() {
      assert_eq!(found("before:2026-12-25"), [1]);
      assert_eq!(found("during:2026-12-25"), [2]);
      assert_eq!(found("after:2026-12-25"), [3]);
   }

   #[test]
   fn all_date_terms_hold_together() {
      assert_eq!(found("after:2026-12-24 before:2026-12-26"), [2]);
      assert_eq!(params("before:2026-12-26 after:2026-12-24").sent, [
         DEC_25..DEC_26
      ]);
      // Dates that cannot all hold find nothing, and are not a problem.
      assert_eq!(found("during:2026-12-24 during:2026-12-26"), []);
      assert_eq!(found("during:2026-12-26 during:2026-12-24"), []);
      assert_eq!(
         found("before:2026-12-24 after:2026-12-25 during:2026-12-25"),
         []
      );
      assert_eq!(params("after:2026-12-25 before:2026-12-25").sent.len(), 1);
      assert_eq!(found("before:1970-01-01"), []);
   }

   /// When `date` starts and ends where `offset` says the clocks are.
   fn day(date: &str, offset: impl Fn(u64) -> i64) -> (u64, u64) {
      let sent = parse(&format!("during:{date}"), None, offset).0.sent;
      (sent[0].start, sent[0].end)
   }

   /// A time zone `before` hours from UTC until `change`, and `after` hours
   /// from then on.
   fn zone(before: i64, change: u64, after: i64) -> impl Fn(u64) -> i64 {
      move |at| {
         if at < change {
            before * 3600
         } else {
            after * 3600
         }
      }
   }

   #[test]
   fn a_day_is_the_local_day() {
      let west = |_| -5 * 3600;
      assert_eq!(
         day("2026-12-25", west),
         (DEC_25 + 5 * HOUR, DEC_26 + 5 * HOUR)
      );
      assert_eq!(parse("before:2026-12-25", None, west).0.sent, [
         0..DEC_25 + 5 * HOUR
      ]);
      assert_eq!(parse("after:2026-12-25", None, west).0.sent, [
         DEC_26 + 5 * HOUR..u64::MAX
      ]);
      let east = |_| 13 * 3600;
      assert_eq!(
         day("2026-12-25", east),
         (DEC_25 - 13 * HOUR, DEC_26 - 13 * HOUR)
      );
      // The first day of 1970 began before time 0 east of Greenwich.
      assert_eq!(day("1970-01-01", east), (0, 11 * HOUR));
   }

   #[test]
   fn a_day_when_the_clocks_change_is_shorter_or_longer() {
      // US Eastern, at 2 am local.
      const MAR_8: u64 = 1_772_928_000_000;
      let spring = zone(-5, MAR_8 + 7 * HOUR, -4);
      assert_eq!(
         day("2026-03-08", &spring),
         (MAR_8 + 5 * HOUR, MAR_8 + 28 * HOUR)
      );
      const NOV_1: u64 = 1_793_491_200_000;
      let autumn = zone(-4, NOV_1 + 6 * HOUR, -5);
      assert_eq!(
         day("2026-11-01", &autumn),
         (NOV_1 + 4 * HOUR, NOV_1 + 29 * HOUR)
      );
   }

   #[test]
   fn before_during_and_after_a_day_leave_no_gap_and_no_overlap() {
      const MAR_8: u64 = 1_772_928_000_000;
      const SEP_6: u64 = 1_788_652_800_000;
      const NOV_1: u64 = 1_793_491_200_000;
      // Clocks forward and back, at night and over midnight.
      for (date, offset) in [
         ("2026-03-08", zone(-5, MAR_8 + 7 * HOUR, -4)),
         ("2026-11-01", zone(-4, NOV_1 + 6 * HOUR, -5)),
         ("2026-09-06", zone(-4, SEP_6 + 4 * HOUR, -3)),
         ("2026-09-05", zone(-4, SEP_6 + 4 * HOUR, -3)),
         ("2026-11-01", zone(-4, NOV_1 + 5 * HOUR, -5)),
         ("2026-10-31", zone(-4, NOV_1 + 5 * HOUR, -5)),
      ] {
         let sent = |term: &str| parse(&format!("{term}:{date}"), None, &offset).0.sent[0].clone();
         let (before, during, after) = (sent("before"), sent("during"), sent("after"));

         assert_eq!(before.start, 0, "{date}");
         assert_eq!(before.end, during.start, "{date}");
         assert_eq!(during.end, after.start, "{date}");
         assert_eq!(after.end, u64::MAX, "{date}");
      }
   }

   #[test]
   fn a_day_whose_midnight_is_skipped_starts_when_the_clocks_jump() {
      // Chile: 00:00 becomes 01:00.
      const SEP_6: u64 = 1_788_652_800_000;
      let chile = zone(-4, SEP_6 + 4 * HOUR, -3);
      assert_eq!(
         day("2026-09-06", &chile),
         (SEP_6 + 4 * HOUR, SEP_6 + 27 * HOUR)
      );
      assert_eq!(day("2026-09-05", &chile).1, SEP_6 + 4 * HOUR);
      // A jump from 23:30 to 00:30 skips midnight too.
      let change = SEP_6 + 3 * HOUR + HOUR / 2;
      assert_eq!(day("2026-09-06", zone(-4, change, -3)).0, change);
   }

   #[test]
   fn a_day_whose_midnight_comes_twice_starts_at_the_first() {
      // Cuba: 01:00 goes back to 00:00.
      const NOV_1: u64 = 1_793_491_200_000;
      let cuba = zone(-4, NOV_1 + 5 * HOUR, -5);
      assert_eq!(
         day("2026-11-01", &cuba),
         (NOV_1 + 4 * HOUR, NOV_1 + 29 * HOUR)
      );
      // 00:30 goes back to 23:30 the day before.
      let goose = zone(-4, NOV_1 + 4 * HOUR + HOUR / 2, -5);
      assert_eq!(day("2026-11-01", goose).0, NOV_1 + 4 * HOUR);
   }

   #[test]
   fn an_offset_that_makes_no_sense_does_not_panic() {
      for offset in [i64::MIN, i64::MAX] {
         let _ = parse("during:2026-12-25 before:1970-01-01", None, |_| offset);
      }
      let _ = parse("during:2026-12-25", None, |at| {
         if at % 2 == 0 { i64::MAX } else { i64::MIN }
      });
   }

   #[test]
   fn odd_characters_are_kept_as_typed() {
      assert_eq!(params(r"% _ \ 🎉é").words, ["%", "_", r"\", "🎉é"]);
      assert_eq!(found(r"100% a_b C:\ 🎉é"), [2]);
      assert_eq!(params(r#""\" x"#).words, [r"\", "x"]);
      assert_eq!(params("é:x from:🎉 ｆrom:a").from, [Name::Text(
         "🎉".to_owned()
      )]);
   }

   #[test]
   fn a_no_break_space_separates_too() {
      assert_eq!(params("a\u{A0}b\u{3000}c").words, ["a", "b", "c"]);
   }

   #[test]
   fn a_leading_at_or_hash_is_dropped_from_a_name() {
      assert_eq!(found("in:#general"), [1]);
      assert_eq!(found("from:@ada"), [1]);
      assert_eq!(found("mentions:@ada"), [2]);
      assert_eq!(found("mentions:@everyone"), [3]);
      assert_eq!(found("mentions:@here"), [3]);
      assert_eq!(found("mentions:@me"), [2]);
      assert_eq!(found("mentions:@roles"), [2]);
      for term in ["from:", "in:", "mentions:"] {
         for sign in ["@", "#"] {
            for value in ["123", "ada", "me", "everyone", "<@1>", "<#1>", "<@&1>"] {
               assert_eq!(
                  params(&format!("{term}{sign}{value}")),
                  params(&format!("{term}{value}")),
                  "{term}{sign}{value}"
               );
            }
         }
      }
      // Only one sign, and only for these terms.
      assert_eq!(params("from:@@ada").from, [Name::Text("@ada".to_owned())]);
      assert_eq!(params("#general @ada").words, ["#general", "@ada"]);
      assert_eq!(problems("has:#link is:@edited").len(), 2);
   }

   #[test]
   fn a_lone_at_or_hash_is_an_empty_value() {
      for text in ["from:@", "in:#", "mentions:@", "mentions:# "] {
         assert_eq!(
            parse(text, None, utc),
            (Params::default(), vec![]),
            "{text:?}"
         );
      }
   }

   #[test]
   fn a_quoted_value_keeps_its_at_or_hash() {
      assert_eq!(params(r#"from:"@ada""#).from, [Name::Text(
         "@ada".to_owned()
      )]);
      assert_eq!(params(r##"in:"#general""##).channels, [Name::Text(
         "#general".to_owned()
      )]);
      assert_eq!(params(r#"mentions:"@me""#).mentions, [Mention::User(
         Name::Text("@me".to_owned())
      )]);
   }

   #[test]
   fn a_sign_before_a_quote_is_skipped() {
      for term in ["from:", "in:", "mentions:"] {
         for sign in ["@", "#"] {
            for value in [r#""Ada L""#, "“off topic”", r#""me""#, r#""@ada""#, r#""""#] {
               assert_eq!(
                  params(&format!("{term}{sign}{value} x")),
                  params(&format!("{term}{value} x")),
                  "{term}{sign}{value}"
               );
            }
         }
      }
      // Only one sign, and only for these terms.
      assert_eq!(params(r#"from:@@"a b""#).from, [Name::Text(
         r#"@"a"#.to_owned()
      )]);
      assert_eq!(params(r#"#"a b""#).words, [r##"#"a"##, r#"b""#]);
   }

   #[test]
   fn curly_quotes_are_quotes() {
      assert_eq!(found("“at eight”"), [1]);
      // Any of the three opens a phrase, and any of them closes it.
      for open in ['"', '“', '”'] {
         for close in ['"', '“', '”'] {
            let text = format!("{open}a b{close}c from:{open}Ada L{close}");
            assert_eq!(params(&text).words, ["a b", "c"], "{text}");
            assert_eq!(
               params(&text).from,
               [Name::Text("Ada L".to_owned())],
               "{text}"
            );
         }
      }
      assert_eq!(params("“from:ada”").words, ["from:ada"]);
      assert_eq!(params("mentions:“me”").mentions, [Mention::User(
         Name::Text("me".to_owned())
      )]);
      assert_eq!(params("“at eight ").words, ["at eight "]);
      assert!(params("“” from:“”").is_empty());
      // Inside a word, and single quotes, are text.
      assert_eq!(params("5” a“b 'c d' ‘e’").words, [
         "5”", "a“b", "'c", "d'", "‘e’"
      ]);
   }

   #[test]
   fn no_input_panics() {
      let mixed = concat!(
         r#"é:"🎉 from:"Ada é" in:<#1> mentions:<@&2> mentions:<@!🎉> has:é is:"é"#,
         r#"" before:2026-é2-01 after:202é-01-01 during:2026-12-25 🎉:from: fro🎉:x "" :" 'é"#,
         r#"from🎉 mentions:me mentions:roles x:"y"#,
         " from:@é in:# mentions:@“é” “🎉” from:”",
      );
      let letters: Vec<char> = mixed.chars().collect();
      for start in 0..letters.len() {
         for end in start..=letters.len() {
            let text: String = letters[start..end].iter().collect();
            let (params, _) = parse(&text, Some(&ada()), utc);
            assert!(params.words.iter().all(|word| !word.is_empty()), "{text:?}");
            let names = params.from.iter().chain(&params.channels);
            assert!(
               names.clone().all(|name| *name != Name::Text(String::new())),
               "{text:?}"
            );
            let _ = parse(&text, None, utc);
         }
      }
   }
}
