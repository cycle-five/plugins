//! Host tests for the modules that do not touch Sunbird. The SDK's allocator
//! does not build off wasm, so the library cannot be a test target; this one
//! compiles those modules by path instead.

// Only the tests call into the modules here, so most of each looks unused.
#![allow(dead_code)]

#[path = "../src/dates.rs"] mod dates;
#[path = "../src/markup.rs"] mod markup;
#[path = "../src/searchable.rs"] mod searchable;
#[path = "../src/text.rs"] mod text;

// `sent` is a list of ranges, and here it often holds just one.
#[allow(clippy::single_range_in_vec_init)]
mod narrowing {
   use std::collections::HashMap;

   use message_search::{
      Has,
      Is,
      Mention,
      Name,
      Params,
   };

   use crate::searchable::{
      Condition,
      Retry,
      embedded,
      has_link,
      media,
      narrowing,
      retry,
   };

   /// Milliseconds from the Unix epoch to 2015, where snowflake time starts.
   const EPOCH: u64 = 1_420_070_400_000;

   fn condition(sql: &str, args: &[&str]) -> Condition {
      Condition {
         sql:  sql.to_owned(),
         args: args.iter().map(|&arg| arg.to_owned()).collect(),
      }
   }

   /// The conditions for `params` where no channel has a name.
   fn plain(params: &Params) -> Vec<Condition> {
      narrowing(params, &HashMap::new())
   }

   fn channels(channels: &[Name]) -> Params {
      Params {
         channels: channels.to_vec(),
         ..Params::default()
      }
   }

   fn has(has: &[Has]) -> Params {
      Params {
         has: has.to_vec(),
         ..Params::default()
      }
   }

   fn words(words: &[&str]) -> Params {
      Params {
         words: words.iter().map(|&word| word.to_owned()).collect(),
         ..Params::default()
      }
   }

   fn is(is: &[Is]) -> Params {
      Params {
         is: is.to_vec(),
         ..Params::default()
      }
   }

   fn sent(sent: &[std::ops::Range<u64>]) -> Params {
      Params {
         sent: sent.to_vec(),
         ..Params::default()
      }
   }

   fn roles(roles: &[u64]) -> Params {
      Params {
         mentions: vec![Mention::Roles(roles.to_vec())],
         ..Params::default()
      }
   }

   /// The ID column's text for the first message sent `ms` after 2015 began.
   fn first(ms: u64) -> String {
      format!("{:020}", ms << 22)
   }

   #[test]
   fn nothing_asked_skips_nothing() {
      assert_eq!(plain(&Params::default()), []);
   }

   #[test]
   fn what_promises_nothing_about_a_row_skips_nothing() {
      let params = Params {
         mentions: vec![Mention::Everyone, Mention::Roles(vec![])],
         has: vec![Has::Link, Has::Embed],
         is: vec![Is::Edited, Is::Deleted],
         ..words(&["é"])
      };

      assert_eq!(plain(&params), []);
   }

   #[test]
   fn what_a_message_carries_is_looked_for_by_its_key() {
      assert_eq!(plain(&has(&[Has::Link])), [condition("(entry LIKE ?)", &[
         "%http%"
      ])]);
      assert_eq!(plain(&has(&[Has::Sticker])), [condition(
         "(entry LIKE ?)",
         &["%sticker_items%"]
      )]);
      // Every kind of file has a name.
      for kind in [Has::File, Has::Sound] {
         assert_eq!(plain(&has(&[kind])), [condition("(entry LIKE ?)", &[
            "%filename%"
         ])]);
      }
      assert_eq!(plain(&has(&[Has::Link, Has::File])), [condition(
         "(entry LIKE ? OR entry LIKE ?)",
         &["%http%", "%filename%"]
      )]);
   }

   /// An embed's type as the entry spells it, the saved message being JSON
   /// inside the entry's JSON.
   const IMAGE: &str = r#"%\"type\":\"image\"%"#;
   const VIDEO: &str = r#"%\"type\":\"video\"%"#;
   const GIFV: &str = r#"%\"type\":\"gifv\"%"#;

   #[test]
   fn a_picture_or_video_may_be_an_embed_too() {
      assert_eq!(plain(&has(&[Has::Image])), [condition(
         "(entry LIKE ? OR entry LIKE ? OR entry LIKE ?)",
         &["%filename%", IMAGE, GIFV]
      )]);
      assert_eq!(plain(&has(&[Has::Video])), [condition(
         "(entry LIKE ? OR entry LIKE ? OR entry LIKE ?)",
         &["%filename%", VIDEO, GIFV]
      )]);
      // Each pattern once.
      assert_eq!(plain(&has(&[Has::Image, Has::Video])), [condition(
         "(entry LIKE ? OR entry LIKE ? OR entry LIKE ? OR entry LIKE ?)",
         &["%filename%", IMAGE, GIFV, VIDEO]
      )]);
   }

   #[test]
   fn an_embed_counts_as_what_it_shows() {
      assert_eq!(embedded("image"), [Has::Image]);
      assert_eq!(embedded("video"), [Has::Video]);
      // A GIF from a link, which plays as a video.
      assert_eq!(embedded("gifv"), [Has::Image, Has::Video]);
      for other in ["rich", "link", "article", ""] {
         assert_eq!(embedded(other), [], "{other}");
      }
   }

   #[test]
   fn only_edited_or_everyone_is_looked_for_as_the_entry_spells_it() {
      assert_eq!(plain(&is(&[Is::Edited])), [condition("(entry LIKE ?)", &[
         "%removed%"
      ])]);
      let everyone = Params {
         mentions: vec![Mention::Everyone],
         ..Params::default()
      };
      // The saved message is JSON inside the entry's JSON.
      assert_eq!(plain(&everyone), [condition("(entry LIKE ?)", &[
         r#"%mention_everyone\":true%"#
      ])]);
   }

   #[test]
   fn a_channel_is_looked_for_by_the_ids_its_name_stands_for() {
      let names = HashMap::from([
         (7, "General".to_owned()),
         (8, "general-two".to_owned()),
         (9, "other".to_owned()),
      ]);
      let id = |id: u64| format!("{id:020}");
      let wanted = channels(&[Name::Text("gener".to_owned()), Name::Id(5)]);

      assert_eq!(narrowing(&wanted, &names), [condition(
         "channel IN (?,?,?)",
         &[&id(5), &id(7), &id(8)]
      )]);
      // No channel goes by it, so nothing can match.
      let unknown = channels(&[Name::Text("nowhere".to_owned())]);
      assert_eq!(narrowing(&unknown, &names), [condition("0", &[])]);
   }

   #[test]
   fn a_name_that_too_many_channels_share_is_left_out() {
      let names = (0..600).map(|id| (id, "general".to_owned())).collect();
      let wanted = channels(&[Name::Text("general".to_owned())]);

      assert_eq!(narrowing(&wanted, &names), []);
   }

   #[test]
   fn each_required_group_is_looked_for_in_the_saved_entry() {
      let params = Params {
         from: vec![Name::Id(5), Name::Text("Ada".to_owned())],
         ..words(&["dinner"])
      };

      assert_eq!(plain(&params), [
         condition("(entry LIKE ?)", &["%dinner%"]),
         condition("(entry LIKE ? OR entry LIKE ?)", &["%5%", "%ada%"]),
      ]);
   }

   #[test]
   fn only_deleted_or_silent_asks_for_the_deleted_column() {
      for asked in [&[Is::Deleted][..], &[Is::Silent], &[
         Is::Silent,
         Is::Deleted,
      ]] {
         assert_eq!(plain(&is(asked)), [condition("deleted = 1", &[])]);
      }
      // Either of these may be a message that is still there.
      assert_eq!(plain(&is(&[Is::Deleted, Is::Edited])), []);
   }

   #[test]
   fn every_clause_narrows_on_its_own() {
      let params = is(&[Is::Edited])
         .and(is(&[Is::Deleted]))
         .and(is(&[Is::Silent]).and(words(&["x"])));

      assert_eq!(plain(&params), [
         condition("(entry LIKE ?)", &["%removed%"]),
         condition("deleted = 1", &[]),
         condition("(entry LIKE ?)", &["%x%"]),
      ]);
   }

   #[test]
   fn a_time_range_becomes_an_id_range() {
      assert_eq!(plain(&sent(&[EPOCH + 100..EPOCH + 200])), [condition(
         "((id >= ? AND id < ?))",
         &[&first(100), &first(200)]
      )]);
      // Open ends, as `before:` and `after:` leave them.
      assert_eq!(plain(&sent(&[0..EPOCH + 200])), [condition(
         "((id < ?))",
         &[&first(200)]
      )]);
      assert_eq!(plain(&sent(&[EPOCH + 100..u64::MAX])), [condition(
         "((id >= ?))",
         &[&first(100)]
      )]);
      assert_eq!(
         plain(&sent(&[EPOCH + 1..EPOCH + 2, EPOCH + 5..EPOCH + 6])),
         [condition(
            "((id >= ? AND id < ?) OR (id >= ? AND id < ?))",
            &[&first(1), &first(2), &first(5), &first(6)]
         )]
      );
   }

   #[test]
   fn a_range_over_all_time_skips_nothing() {
      assert_eq!(plain(&sent(&[0..u64::MAX])), []);
      assert_eq!(plain(&sent(&[EPOCH + 1..EPOCH + 2, 0..u64::MAX])), []);
   }

   #[test]
   fn a_range_no_id_falls_in_skips_everything() {
      // Too late for any ID to have been made.
      assert_eq!(plain(&sent(&[u64::MAX - 1..u64::MAX])), [condition(
         "0",
         &[]
      )]);
      // Over before the first ID.
      assert_eq!(plain(&sent(&[0..EPOCH])), [condition("((id < ?))", &[
         &first(0)
      ])]);
      // Empty.
      assert_eq!(plain(&sent(&[EPOCH + 9..EPOCH + 9])), [condition(
         "((id >= ? AND id < ?))",
         &[&first(9), &first(9)]
      )]);
   }

   #[test]
   fn nobodys_roles_skip_everything() {
      assert_eq!(plain(&roles(&[])), [condition("0", &[])]);
      assert_eq!(plain(&words(&[]).and(roles(&[]))), [condition("0", &[])]);
   }

   /// Any entry whose message mentions a role, whether its ID is written as a
   /// string or a number.
   fn some_role() -> Condition {
      condition("entry GLOB ?", &[r#"*mention_roles\":[[][\0-9]*"#])
   }

   #[test]
   fn only_roles_ask_for_some_role_before_the_list() {
      // Every `LIKE` is one more pass over a row, and most rows mention no role
      // at all, so this goes first.
      assert_eq!(plain(&roles(&[5, 6])), [
         some_role(),
         condition("(entry LIKE ? OR entry LIKE ?)", &["%5%", "%6%"]),
      ]);
      // In a clause joined to others too, as the menu's is, and only once.
      assert_eq!(plain(&words(&["a"]).and(roles(&[5])).and(roles(&[6]))), [
         some_role(),
         condition("(entry LIKE ?)", &["%a%"]),
         condition("(entry LIKE ?)", &["%5%"]),
         condition("(entry LIKE ?)", &["%6%"]),
      ]);
   }

   #[test]
   fn too_many_roles_to_list_ask_only_for_some_role() {
      let many: Vec<u64> = (1000..2000).collect();
      assert_eq!(plain(&roles(&many)), [some_role()]);
      assert_eq!(plain(&roles(&many).and(words(&["a"]))), [
         some_role(),
         condition("(entry LIKE ?)", &["%a%"]),
      ]);
      // A list that other values leave no room for counts too.
      let forty: Vec<u64> = (1000..1040).collect();
      let words: Vec<String> = (0..20).map(|n| format!("w{n}")).collect();
      let found = plain(&Params {
         words,
         ..roles(&forty)
      });
      assert_eq!(found.first(), Some(&some_role()));
      assert_eq!(found.len(), 21);
      // A mention of anything else is as good.
      let or_everyone = Params {
         mentions: vec![Mention::Roles(many), Mention::Everyone],
         ..Params::default()
      };
      assert_eq!(plain(&or_everyone), []);
   }

   #[test]
   fn a_narrowed_read_is_tried_smaller_only_twice() {
      assert_eq!(retry(200, 1, true), Retry::Smaller);
      assert_eq!(retry(100, 2, true), Retry::Smaller);
      assert_eq!(retry(50, 3, true), Retry::Unnarrowed);
      // Nothing smaller to try.
      assert_eq!(retry(1, 1, true), Retry::Unnarrowed);
      // Large entries may take many halvings.
      assert_eq!(retry(3, 7, false), Retry::Smaller);
      assert_eq!(retry(1, 8, false), Retry::GiveUp);
   }

   #[test]
   fn more_values_than_a_query_should_hold_are_left_out() {
      // However much is asked, the query stays small enough for SQLite.
      let words: Vec<String> = (0..500).map(|n| format!("w{n}")).collect();
      let ranges = (0..500).map(|n| EPOCH + n * 2..EPOCH + n * 2 + 1).collect();
      let found = plain(&Params {
         words,
         sent: ranges,
         ..Params::default()
      });
      let values: usize = found.iter().map(|condition| condition.args.len()).sum();
      assert!((1..=48).contains(&values), "{values}");
   }

   #[test]
   fn a_word_too_long_for_a_pattern_is_left_out() {
      assert_eq!(plain(&words(&[&"a".repeat(100_000)])), []);
   }

   #[test]
   fn links_are_found_whatever_their_case() {
      assert!(has_link("see https://x.y"));
      assert!(has_link("HTTP://X"));
      assert!(!has_link("http: //x and www.x.y"));
   }

   #[test]
   fn a_file_is_known_by_its_type_or_else_its_name() {
      assert_eq!(media(Some("image/png"), "a"), Some(Has::Image));
      assert_eq!(media(Some("video/mp4"), "a"), Some(Has::Video));
      assert_eq!(media(Some("audio/ogg"), "a"), Some(Has::Sound));
      assert_eq!(media(Some("text/plain"), "a.png"), None);
      assert_eq!(media(None, "a.b.JPG"), Some(Has::Image));
      assert_eq!(media(Some(""), "a.webm"), Some(Has::Video));
      assert_eq!(media(None, "a.mp3"), Some(Has::Sound));
      assert_eq!(media(None, "png"), None);
      assert_eq!(media(None, "a.zip"), None);
   }
}
