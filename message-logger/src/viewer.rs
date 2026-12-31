//! The message log, a dialog listing deleted and edited messages newest first,
//! with a search box and a menu that narrow it.

use message_search::{
   Asker,
   Mention,
   Name,
   Params,
   Problem,
   parse,
};
use sunbird::plugin::ui::{
   Button,
   ButtonStyle,
   Input,
   InputStyle,
   Scroll,
   Select,
   TextStyle,
};

use super::{
   find,
   items::{
      items,
      line,
   },
   pace::Pace,
   searchable,
   *,
};

/// Messages added to the log at a time.
const SHOWN: usize = 25;

/// The most rows read at once while looking for ones to show.
const MOST_READ: usize = 200;

/// How long typing must pause before the text is searched for.
const PAUSE_MS: u32 = 300;

/// Where a page of the log starts: the `(at, id)` of the row before it.
type Key = (u64, u64);

/// Entries to show, and where the next page starts if any are left.
type Page = (Vec<Entry>, Option<Key>);

/// What the menu beside the search box asks for.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Menu {
   #[default]
   Everything,
   Me,
   Roles,
   Everyone,
}

impl Menu {
   const ALL: [Menu; 4] = [Menu::Everything, Menu::Me, Menu::Roles, Menu::Everyone];

   /// What the menu reports when this is picked.
   fn value(self) -> &'static str {
      match self {
         Menu::Everything => "everything",
         Menu::Me => "me",
         Menu::Roles => "roles",
         Menu::Everyone => "everyone",
      }
   }

   fn label(self) -> &'static str {
      match self {
         Menu::Everything => "Everything",
         Menu::Me => "Mentions me",
         Menu::Roles => "Mentions my roles",
         Menu::Everyone => "Mentions @everyone",
      }
   }
}

/// The open dialog.
///
/// A search is asked for by typing, Enter (which the host does not pass on) or
/// a menu pick, and each gets a new number. Only the one numbered `latest` may still change what is on screen.
struct Viewer {
   /// Closes the dialog when dropped.
   _dialog:   Mounted,
   /// Holds the box and menu, the notes, and the list.
   root:      Node,
   /// The lines under the box.
   notes:     Node,
   /// The notes about the results shown.
   noted:     Vec<Node>,
   /// The "Searching..." note, while a search runs.
   searching: Option<Node>,
   /// The scrolled results. New results get a new one, which starts at the
   /// top.
   list:      Node,
   /// What the box holds.
   text:      String,
   menu:      Menu,
   /// The number of the latest search asked for.
   latest:    u64,
   /// The number of the search that found what `list` holds.
   shown:     u64,
   /// What the shown results were found with, so "Load more" continues them
   /// whatever has been typed since.
   params:    Rc<Params>,
   /// The "Load more" button, and where it reads from, while older messages are
   /// left.
   more:      Option<(Node, Key)>,
   /// A "Load more" is being read, so another press is ignored.
   loading:   bool,
}

thread_local! {
   /// The open log, if any.
   static VIEWER: RefCell<Option<Viewer>> = const { RefCell::new(None) };
   /// Counts closes, so a read can tell that its dialog is no longer wanted.
   static CLOSES: Flag<u64> = const { Flag::new(0) };
   /// The last number given to a search or a dialog's first page.
   static SEARCHES: Flag<u64> = const { Flag::new(0) };
   /// Channel names, once a search of this dialog has needed them.
   static CHANNELS: RefCell<Option<Rc<HashMap<u64, String>>>> = const { RefCell::new(None) };
   /// The account and its roles, once a search of this dialog has needed them.
   static ASKER: RefCell<Option<Asker>> = const { RefCell::new(None) };
}

/// Closes the log, and drops whatever is still being read for it.
pub(super) fn close() {
   CLOSES.set(CLOSES.get().wrapping_add(1));
   VIEWER.take();
   CHANNELS.take();
   ASKER.take();
}

/// The channel names matching `params` takes, read from Discord's cache the
/// first time this dialog needs them.
async fn channels(params: &Params) -> Result<Rc<HashMap<u64, String>>, String> {
   if !find::names_channels(params) {
      return Ok(Rc::default());
   }
   if let Some(names) = CHANNELS.with_borrow(Clone::clone) {
      return Ok(names);
   }
   let closes = CLOSES.get();
   // A failed read is not kept, so the next search tries again.
   let names = Rc::new(find::channel_names().await?);
   if CLOSES.get() == closes {
      CHANNELS.set(Some(Rc::clone(&names)));
   }
   Ok(names)
}

/// The account with its roles, read once for the dialog. `None` if the roles
/// could not be read, which is not remembered.
async fn with_roles() -> Option<Asker> {
   if let Some(asker) = ASKER.with_borrow(Clone::clone) {
      return Some(asker);
   }
   let closes = CLOSES.get();
   let asker = find::asker().await.filter(|me| me.roles_known)?.asker;
   if CLOSES.get() == closes {
      ASKER.set(Some(asker.clone()));
   }
   Some(asker)
}

/// What the box's `text` and the `menu` ask for together, and the notes to
/// show under them. No parameters when the search cannot be answered at all.
async fn question(text: &str, menu: Menu) -> (Option<Params>, Vec<String>) {
   let offset = |at| i64::from(local_offset(at).unwrap_or(0));
   let account = STATE.with_borrow(|state| state.account);
   // Enough for "mentions:me", so roles are only looked up when needed.
   let mut asker = account.map(|id| {
      Asker {
         id,
         roles: Vec::new(),
      }
   });
   let (mut typed, problems) = parse(text, asker.as_ref(), offset);
   let mut notes = problems.iter().map(ToString::to_string).collect::<Vec<_>>();
   // "mentions:roles" read without roles; a pasted role always has one.
   let typed_roles = typed
      .mentions
      .iter()
      .any(|mention| matches!(mention, Mention::Roles(roles) if roles.is_empty()));
   if asker.is_some() && (typed_roles || menu == Menu::Roles) {
      let Some(known) = with_roles().await else {
         notes.push("Your roles could not be read".to_owned());
         return (None, notes);
      };
      (typed, _) = parse(text, Some(&known), offset);
      asker = Some(known);
   }
   let mention = match (menu, asker) {
      (Menu::Everything, _) => return (Some(typed), notes),
      (Menu::Everyone, _) => Ok(Mention::Everyone),
      (Menu::Me, Some(asker)) => Ok(Mention::User(Name::Id(asker.id))),
      (Menu::Roles, Some(asker)) => Ok(Mention::Roles(asker.roles)),
      (Menu::Me, None) => Err(Problem::MeNeedsAsker),
      (Menu::Roles, None) => Err(Problem::RolesNeedAsker),
   };
   match mention {
      Ok(mention) => {
         let picked = Params {
            mentions: vec![mention],
            ..Params::default()
         };
         (Some(typed.and(picked)), notes)
      },
      Err(problem) => {
         let note = problem.to_string();
         // The box may have said so already.
         if !notes.contains(&note) {
            notes.push(note);
         }
         (None, notes)
      },
   }
}

/// Whether an item for `entry` would hold only its labels, as for a delete of a
/// message this client never had.
fn bare(entry: &Entry) -> bool {
   entry.message.is_none()
      && entry.content.trim().is_empty()
      && entry.attachments.is_empty()
      && entry.changes.is_empty()
}

/// Up to [`SHOWN`] entries matching `params` to show from `before` on, and
/// where the next page starts if any are left. Unreadable, ignored and bare
/// entries are passed over. Pauses every few milliseconds, and stops early,
/// with a result nothing uses, once the result is no longer `wanted`.
async fn load(
   mut before: Option<Key>,
   params: &Params,
   wanted: &impl Fn() -> bool,
) -> Result<Page, String> {
   let channels = channels(params).await?;
   let mut narrow = searchable::narrowing(params, &channels);
   let mut found = Vec::new();
   // One more than is shown, to know whether anything is left.
   let mut size = SHOWN + 1;
   let mut pace = Pace::new();
   loop {
      let rows = history::page(before, size, &mut narrow, &mut pace, || !wanted()).await?;
      if rows.is_empty() || !wanted() {
         return Ok((found, None));
      }
      let options = Options::load();
      let account = STATE.with_borrow(|state| state.account);
      let held = found.len();
      for (at, id, entry) in rows {
         // A close, a newer search or an account switch may come in a pause.
         pace.rest().await;
         if !wanted() {
            return Ok((found, None));
         }
         if let Some(entry) = entry
            && has_history(&entry)
            && !bare(&entry)
            && !excluded_entry(&options, &entry, account)
         {
            let row = find::Found::new(at, id, entry, &channels);
            if params.matches(&row.message()) {
               if found.len() == SHOWN {
                  return Ok((found, before));
               }
               found.push(row.entry);
            }
         }
         before = Some((at, id));
      }
      // A long run of hidden rows is crossed in fewer reads.
      if found.len() == held {
         size = (size * 2).min(MOST_READ);
      }
   }
}

/// Reads a page for the dialog. `None` if it is no longer `wanted`, as after a
/// close or an account switch, or the read failed, which is reported.
async fn read_page(
   before: Option<Key>,
   params: &Params,
   wanted: &impl Fn() -> bool,
) -> Option<Page> {
   let loaded = load(before, params, wanted).await;
   // A switch nothing has drawn yet closes the dialog here.
   read_account();
   if !wanted() {
      return None;
   }
   loaded
      .inspect_err(|err| {
         write(Level::Warn, &format!("reading the message log: {err}"));
         toast("Could not load message history");
      })
      .ok()
}

/// Opens the log on its newest page.
pub(super) async fn open() {
   read_account();
   close();
   let closes = CLOSES.get();
   let wanted = || CLOSES.get() == closes;
   let Some(page) = read_page(None, &Params::default(), &wanted).await else {
      return;
   };
   match show(page) {
      Ok(viewer) => VIEWER.set(Some(viewer)),
      Err(err) => draw_failed(&err),
   }
}

/// Answers a press whose items could not be drawn.
fn draw_failed(err: &UiError) {
   write(Level::Warn, &format!("message log: {err:?}"));
   toast("Could not load message history");
}

/// Searches for what was typed in the box, once typing pauses.
pub(super) async fn typed(text: String) {
   let Some(number) = ask(|viewer| viewer.text = text) else {
      return;
   };
   // Calls to a plugin run alongside each other, so waiting here holds up
   // neither later keystrokes nor anything else.
   sleep(PAUSE_MS).await;
   search(number).await;
}

/// Searches for the box's text at once, for Enter.
pub(super) async fn entered(text: String) {
   if let Some(number) = ask(|viewer| viewer.text = text) {
      search(number).await;
   }
}

/// Searches again with what the menu now says.
pub(super) async fn picked(value: &str) {
   let Some(menu) = Menu::ALL.into_iter().find(|menu| menu.value() == value) else {
      return;
   };
   if let Some(number) = ask(|viewer| viewer.menu = menu) {
      search(number).await;
   }
}

/// A number no search or dialog has had, so that a read for one is never taken
/// for another's.
fn next_number() -> u64 {
   let number = SEARCHES.get().wrapping_add(1);
   SEARCHES.set(number);
   number
}

/// Records a `change` to what is searched for and numbers the search for it,
/// which outdates every earlier one. `None` without an open log.
fn ask(change: impl FnOnce(&mut Viewer)) -> Option<u64> {
   read_account();
   let number = next_number();
   VIEWER.with_borrow_mut(|viewer| {
      let viewer = viewer.as_mut()?;
      change(viewer);
      viewer.latest = number;
      Some(number)
   })
}

/// Runs search `number` and shows what it finds, unless a later search or a
/// close overtakes it.
async fn search(number: u64) {
   let wanted = || {
      VIEWER.with_borrow(|viewer| {
         viewer
            .as_ref()
            .is_some_and(|viewer| viewer.latest == number)
      })
   };
   read_account();
   let asked = VIEWER.with_borrow_mut(|viewer| {
      let viewer = viewer.as_mut().filter(|viewer| viewer.latest == number)?;
      viewer.say_searching();
      Some((viewer.text.clone(), viewer.menu))
   });
   let Some((text, menu)) = asked else {
      return;
   };
   let (params, notes) = question(&text, menu).await;
   read_account();
   if !wanted() {
      return;
   }
   let page = match &params {
      Some(params) => read_page(None, params, &wanted).await,
      None => Some((Vec::new(), None)),
   };
   if !wanted() {
      return;
   }
   VIEWER.with_borrow_mut(|viewer| {
      let Some(viewer) = viewer else {
         return;
      };
      viewer.stop_searching();
      // A failed read, already reported, leaves the old results.
      let Some(page) = page else {
         return;
      };
      if let Err(err) = viewer.replace(params, page, &notes) {
         return draw_failed(&err);
      }
      viewer.shown = number;
   });
}

/// Adds the next page to the open log.
pub(super) async fn more() {
   read_account();
   let asked = VIEWER.with_borrow_mut(|viewer| {
      let viewer = viewer.as_mut().filter(|viewer| !viewer.loading)?;
      let before = viewer.more.as_ref()?.1;
      viewer.loading = true;
      Some((before, Rc::clone(&viewer.params), viewer.shown))
   });
   let Some((before, params, shown)) = asked else {
      return;
   };
   // Wanted while the results it continues are still the ones shown.
   let wanted =
      || VIEWER.with_borrow(|viewer| viewer.as_ref().is_some_and(|viewer| viewer.shown == shown));
   let page = read_page(Some(before), &params, &wanted).await;
   if !wanted() {
      return;
   }
   VIEWER.with_borrow_mut(|viewer| {
      let Some(viewer) = viewer else {
         return;
      };
      viewer.loading = false;
      let Some((entries, next)) = page else {
         return;
      };
      // On failure the button stays, to read the same page again.
      let items = match items(&entries) {
         Ok(items) => items,
         Err(err) => return draw_failed(&err),
      };
      let Some((button, _)) = viewer.more.take() else {
         return;
      };
      viewer.list.remove(&button);
      for item in items {
         viewer.list.insert(&item, None);
      }
      viewer.more = next.map(|next| {
         viewer.list.insert(&button, None);
         (button, next)
      });
   });
}

impl Viewer {
   fn say_searching(&mut self) {
      if self.searching.is_none()
         && let Ok(note) = line("Searching...", TextStyle::Muted)
      {
         self.notes.insert(&note, None);
         self.searching = Some(note);
      }
   }

   fn stop_searching(&mut self) {
      if let Some(note) = self.searching.take() {
         self.notes.remove(&note);
      }
   }

   /// Shows what a search for `params` found in place of the old results, with
   /// its `notes`. No parameters means it could not be answered.
   fn replace(
      &mut self,
      params: Option<Params>,
      (entries, next): Page,
      notes: &[String],
   ) -> Result<(), UiError> {
      let empty = params.as_ref().map(|params| {
         if params.is_empty() {
            NOTHING_LOGGED
         } else {
            "No messages match"
         }
      });
      let (list, more) = results(&entries, next, empty)?;
      let noted = notes
         .iter()
         .map(|note| line(note, TextStyle::Muted))
         .collect::<Result<Vec<_>, _>>()?;
      for note in self.noted.drain(..) {
         self.notes.remove(&note);
      }
      for note in &noted {
         self.notes.insert(note, None);
      }
      self.noted = noted;
      self.root.remove(&self.list);
      self.root.insert(&list, None);
      self.list = list;
      self.more = more;
      self.params = Rc::new(params.unwrap_or_default());
      self.loading = false;
      Ok(())
   }
}

/// What a log with nothing in it says.
const NOTHING_LOGGED: &str = "No deleted or edited messages yet";

/// A list of the `entries`, saying `empty` if there are none, with its "Load
/// more" button if there is a `next` page.
fn results(
   entries: &[Entry],
   next: Option<Key>,
   empty: Option<&str>,
) -> Result<(Node, Option<(Node, Key)>), UiError> {
   let list = Node::create(
      Hook::Logs.into(),
      &Component::Scroll(Scroll {
         max_height: Some(560),
         columns:    1,
      }),
   )?;
   if entries.is_empty()
      && let Some(empty) = empty
   {
      list.insert(&line(empty, TextStyle::Muted)?, None);
   }
   for item in items(entries)? {
      list.insert(&item, None);
   }
   let more = match next {
      Some(next) => {
         let button = Node::create(
            Hook::LogsMore.into(),
            &Component::Button(Button {
               label:    "Load more".to_owned(),
               icon:     None,
               style:    ButtonStyle::Secondary,
               active:   false,
               disabled: false,
            }),
         )?;
         list.insert(&button, None);
         Some((button, next))
      },
      None => None,
   };
   Ok((list, more))
}

/// The search box and the menu beside it.
fn controls() -> Result<Node, UiError> {
   let row = Node::create(
      Hook::Logs.into(),
      &Component::Row(Stack {
         gap:   Space::Sm,
         align: Align::Center,
         wrap:  false,
      }),
   )?;
   let search = Node::create(
      Hook::LogsSearch.into(),
      &Component::Input(Input {
         initial:     String::new(),
         placeholder: "Search, or from: in: mentions: has: is: before: after: during:".to_owned(),
         style:       InputStyle::Search,
         multiline:   false,
      }),
   )?;
   let menu = Node::create_select(Hook::LogsFilter.into(), &Select {
      entries:  Menu::ALL
         .into_iter()
         .map(|menu| {
            SelectEntry {
               value: menu.value().to_owned(),
               label: menu.label().to_owned(),
            }
         })
         .collect(),
      selected: Some(Menu::default().value().to_owned()),
   })?;
   row.insert(&search, None);
   row.insert(&menu, None);
   Ok(row)
}

/// A column of nodes `gap` apart.
fn column(gap: Space) -> Result<Node, UiError> {
   Node::create(
      Hook::Logs.into(),
      &Component::Column(Stack {
         gap,
         align: Align::Stretch,
         wrap: false,
      }),
   )
}

/// Opens the dialog on its first, unfiltered page.
fn show((entries, next): Page) -> Result<Viewer, UiError> {
   let root = column(Space::Sm)?;
   let notes = column(Space::Xs)?;
   let (list, more) = results(&entries, next, Some(NOTHING_LOGGED))?;
   root.insert(&controls()?, None);
   root.insert(&notes, None);
   root.insert(&list, None);
   let dialog = open_dialog(
      &Dialog {
         title:    "Message Logs".to_owned(),
         subtitle: None,
         size:     DialogSize::Large,
      },
      &root,
      None,
   )?;
   let number = next_number();
   Ok(Viewer {
      _dialog: dialog,
      root,
      notes,
      noted: Vec::new(),
      searching: None,
      list,
      text: String::new(),
      menu: Menu::default(),
      latest: number,
      shown: number,
      params: Rc::default(),
      more,
      loading: false,
   })
}
