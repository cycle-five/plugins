# message-search

Search over Discord messages: messages and search parameters in, matching messages out. It is the
search behind the message log of [`message-logger`](..), and usable without it.

It only decides what matches. Fetching, storing, paging and ordering messages are yours, as is
knowing who is asking, what their roles are, what channels are called and what time zone they are
in. It does not rank results, match typos or exclude terms, and it keeps no index.

It has no dependencies and builds on stable Rust, 1.88 or later. It is not on crates.io and its
interface may change:

```toml
[dependencies]
message-search = { git = "https://github.com/sunbird-tools/plugins" }
```

## Saying what to look for

Both ways give a `Params`:

- `parse` reads text as a person types it, such as `from:ada has:link dinner`, and returns a note
  for each kind of thing it could not use. Its docs list the terms.
- Your program fills in `Params` itself, say from command options.

`Params::and` combines two, so that both must match. Then filter with `search`, or ask about one
message with `Params::matches`.

## Your own message type

There is no trait to implement. You pass `search` a function that reads one of your values as a
`Message`, which only borrows. Fill in what you know and leave the rest at its default.

```rust
use message_search::{Asker, Message, Params, User, parse, search};

struct Post {
   id:        u64,
   author_id: u64,
   author:    String,
   body:      String,
}

fn read(post: &Post) -> Message<'_> {
   Message {
      id: post.id,
      author: Some(User {
         id:           post.author_id,
         username:     &post.author,
         display_name: None,
      }),
      texts: vec![&post.body],
      ..Message::default()
   }
}

let posts = [
   Post { id: 2, author_id: 7, author: "ada".to_owned(), body: "Dinner at eight?".to_owned() },
   Post { id: 1, author_id: 8, author: "bob".to_owned(), body: "lunch".to_owned() },
];

// Typed text. The asker is who "me" and "my roles" are, and the last argument
// gives the local time zone's seconds east of UTC at a time.
let asker = Asker { id: 100, roles: Some(vec![500]) };
let (params, problems) = parse("from:ada dinner", Some(&asker), |_| 0);
assert!(problems.is_empty());
let found: Vec<u64> = search(&posts, &params, |&post| read(post))
   .map(|post| post.id)
   .collect();
assert_eq!(found, [2]);

// Or build the parameters.
let params = Params {
   words: vec!["lunch".to_owned()],
   ..Params::default()
};
let found: Vec<u64> = search(&posts, &params, |&post| read(post))
   .map(|post| post.id)
   .collect();
assert_eq!(found, [1]);
```

`search` keeps the order you give it and is lazy, so taking the first 25 matches reads no further
than the 25th.

## Without an asker

Pass `None` when nobody is signed in. `from:me`, `mentions:me` and `mentions:roles` are then
problems and are left out, and everything else works. The asker's `roles` are `None`
when you do not know them, which makes `mentions:roles` a problem in the same way. An empty list
says they have none.

```rust
use message_search::{Problem, parse};

let (params, problems) = parse("mentions:me dinner", None, |_| 0);
assert_eq!(problems, [Problem::MeNeedsAsker]);
assert_eq!(problems[0].to_string(), "mentions:me needs a signed-in account");
assert_eq!(params.words, ["dinner"]);
```

## Skipping messages early

`Params::required` returns groups of strings. A match, written as JSON with its names, IDs and
texts, contains at least one string from every group, ignoring the case of English letters. So you
can skip other messages before building them, say with `LIKE` in a database (`OR` within a group,
`AND` between groups). Using it is optional, and what it lets through must still be matched; its
docs give the exact terms.

## Tests

In a checkout of the repository, run them from a directory outside it, since its
`.cargo/config.toml` builds for wasm:

```sh
cargo test --manifest-path <plugins>/Cargo.toml -p message-search
```

## License

Under either the [MIT license](LICENSE-MIT) or the [EUPL-1.2](LICENSE-EUPL), as you choose. This
covers the library only. The rest of the repository is under the EUPL-1.2.
