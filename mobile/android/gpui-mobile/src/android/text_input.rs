//! The keyboard's copy of the focused text. `GpuiInputActivity`'s proxy holds the
//! field's text, its selection and the part being composed, as a native `EditText`
//! does, so the keyboard sees what is around the cursor: for its suggestions, its
//! capitals, and the feedback of a held delete key, which it gives only while there
//! is text to delete. The keyboard's edits come on the UI thread as the proxy's new
//! state, are queued, then applied on GPUI's native thread as the difference from
//! the state before; what GPUI changes itself (a tap moving the cursor, a field
//! cleared, an edit it refused) goes back to the proxy after the frame ([`sync`]).

use gpui::{
    DispatchEventResult, KeyDownEvent, Keystroke, Modifiers, PlatformInput, PlatformInputHandler,
};
use parking_lot::Mutex;
use std::{
    cell::RefCell,
    collections::VecDeque,
    ops::Range,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

static SESSION: AtomicU64 = AtomicU64::new(0);
static EVENTS: Mutex<VecDeque<ImeEvent>> = Mutex::new(VecDeque::new());

/// What the proxy holds, as far as GPUI's thread knows; `None` while no keyboard is up.
static MIRROR: Mutex<Option<Mirror>> = Mutex::new(None);

/// A field's text as the keyboard sees it, its offsets in UTF-16 units as Android's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Mirror {
    pub text: String,
    pub selection: Range<usize>,
    /// The part the keyboard is composing: GPUI's marked text.
    pub composing: Option<Range<usize>>,
}

/// What the keyboard did, for the session it was in.
pub(super) enum ImeEvent {
    /// The proxy after the keyboard edited it or moved its selection.
    State { session: u64, mirror: Mirror },
    /// The keyboard's Done, or Back while it was up.
    Done { session: u64 },
    /// The keyboard's action key (Search, Go), or Enter in a field of one
    /// line: GPUI's field hears Enter, as from a hardware keyboard.
    Action { session: u64 },
    Terminal { session: u64, text: Option<String> },
}

impl ImeEvent {
    fn session(&self) -> u64 {
        match self {
            ImeEvent::State { session, .. } | ImeEvent::Terminal { session, .. } | ImeEvent::Done { session } | ImeEvent::Action { session } => *session,
        }
    }
}

/// One step of bringing GPUI's field to what the keyboard made of its copy.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// End GPUI's marked text, keeping it as typed.
    Unmark,
    /// Put the text in place of the range of the field.
    Replace(Range<usize>, String),
    /// Put the text in place of the range, marked as composed, with the selection
    /// at the range given in it (else after it).
    Mark(Range<usize>, String, Option<Range<usize>>),
    /// Select the range, unless it already is.
    Select(Range<usize>),
}

/// A new session: what the keyboard queued in older ones is dropped.
fn new_session() -> u64 {
    let session = SESSION.fetch_add(1, Ordering::AcqRel) + 1;
    EVENTS.lock().clear();
    session
}

/// The keyboard comes up on an empty proxy, in the session returned; the focused
/// field's text follows at the next [`sync`].
pub(super) fn begin() -> u64 {
    *MIRROR.lock() = Some(Mirror::default());
    new_session()
}

/// The keyboard goes away, its last session with it.
pub(super) fn end() -> u64 {
    *MIRROR.lock() = None;
    new_session()
}

/// Whether `session` is the keyboard's session now: it still edits the field it
/// was in.
pub(super) fn is_current(session: u64) -> bool {
    session == SESSION.load(Ordering::Acquire)
}

pub(super) fn enqueue(event: ImeEvent) {
    if event.session() == SESSION.load(Ordering::Acquire) {
        EVENTS.lock().push_back(event);
        crate::mark_text_input_dirty();
    }
}

pub(super) fn drain(
    slot: &Rc<RefCell<Option<PlatformInputHandler>>>,
    input: &mut dyn FnMut(PlatformInput) -> DispatchEventResult,
) {
    let events = std::mem::take(&mut *EVENTS.lock());
    for event in events {
        if event.session() != SESSION.load(Ordering::Acquire) {
            continue;
        }
        let mirror = match event {
            ImeEvent::Done { .. } => {
                finish_composition(slot);
                input(key_down("escape"));
                continue;
            }
            ImeEvent::Action { .. } => {
                finish_composition(slot);
                input(key_down("enter"));
                continue;
            }
            ImeEvent::Terminal { text, .. } => {
                if let Some(text) = text {
                    let Some(mut handler) = slot.borrow_mut().take() else { continue };
                    handler.replace_text_in_range(None, &text);
                    put_back(slot, handler);
                } else {
                    input(key_down("backspace"));
                }
                continue;
            }
            ImeEvent::State { mirror, .. } => mirror,
        };
        let before = MIRROR.lock().replace(mirror.clone()).unwrap_or_default();
        // No RefCell borrow spans a GPUI update (which may replace the handler).
        let Some(mut handler) = slot.borrow_mut().take() else {
            forward_legacy_text(&before, &mirror, |text| {
                crate::dispatch_text_input(text);
            });
            continue;
        };
        for step in steps(&before, &mirror, handler.marked_text_range().is_some()) {
            apply(&mut handler, step);
        }
        put_back(slot, handler);
    }
}

/// `key` pressed, as a hardware keyboard presses it.
fn key_down(key: &str) -> PlatformInput {
    PlatformInput::KeyDown(KeyDownEvent {
        keystroke: Keystroke {
            key: key.into(),
            key_char: None,
            modifiers: Modifiers::default(),
        },
        is_held: false,
        prefer_character_input: false,
    })
}

/// End what the keyboard is composing: GPUI keeps it as typed, and [`sync`] then
/// has the proxy end it too.
pub(super) fn finish_composition(slot: &Rc<RefCell<Option<PlatformInputHandler>>>) {
    let Some(mut handler) = slot.borrow_mut().take() else {
        return;
    };
    if handler.marked_text_range().is_some() {
        handler.unmark_text();
    }
    put_back(slot, handler);
}

/// Bring the proxy to what the focused field holds, when GPUI changed it itself
/// or didn't take the keyboard's edit as made. The proxy starts a new session
/// from it, the keyboard reading it afresh, and drops what was composed.
pub(super) fn sync(slot: &Rc<RefCell<Option<PlatformInputHandler>>>) {
    let Some(held) = MIRROR.lock().clone() else {
        return;
    };
    let Some(mut handler) = slot.borrow_mut().take() else {
        return;
    };
    let field = read(&mut handler);
    let field = match field {
        Some(field) if field != held => field,
        _ => {
            put_back(slot, handler);
            return;
        }
    };
    if field.composing.is_some() {
        handler.unmark_text();
    }
    put_back(slot, handler);
    let field = Mirror {
        composing: None,
        ..field
    };
    let session = new_session();
    super::jni::mirror_keyboard(session, &field.text, field.selection.clone());
    *MIRROR.lock() = Some(field);
}

/// The handler back in its slot, unless GPUI put a new one there meanwhile.
fn put_back(slot: &Rc<RefCell<Option<PlatformInputHandler>>>, handler: PlatformInputHandler) {
    let mut current = slot.borrow_mut();
    if current.is_none() {
        *current = Some(handler);
    }
}

/// The focused field, as the keyboard's copy of it would be.
fn read(handler: &mut PlatformInputHandler) -> Option<Mirror> {
    let selection = handler.selected_text_range(false)?.range;
    let mut adjusted = None;
    let text = handler.text_for_range(0..usize::MAX, &mut adjusted)?;
    Some(Mirror {
        text,
        selection,
        composing: handler.marked_text_range(),
    })
}

fn apply(handler: &mut PlatformInputHandler, step: Step) {
    match step {
        Step::Unmark => handler.unmark_text(),
        Step::Replace(range, text) => handler.replace_text_in_range(Some(range), &text),
        Step::Mark(range, text, selected) => {
            handler.replace_and_mark_text_in_range(Some(range), &text, selected)
        }
        Step::Select(range) => {
            if handler.selected_text_range(false).map(|selection| selection.range) != Some(range.clone()) {
                handler.set_selected_text_range(range);
            }
        }
    }
}

/// The steps that bring GPUI's field, holding `before` (with marked text when
/// `marked`), to what the keyboard made of it, `after`: the text between what
/// both start and end with replaced, the composing part marked, the selection moved.
fn steps(before: &Mirror, after: &Mirror, marked: bool) -> Vec<Step> {
    let old: Vec<u16> = before.text.encode_utf16().collect();
    let new: Vec<u16> = after.text.encode_utf16().collect();
    let changed = changed_ranges(&old, &new);
    let composing = after
        .composing
        .clone()
        .filter(|composing| composing.start <= composing.end && composing.end <= new.len());
    let mut steps = Vec::new();
    let Some(composing) = composing else {
        if marked {
            steps.push(Step::Unmark);
        }
        if let Some((old_range, new_range)) = changed {
            steps.push(Step::Replace(old_range, String::from_utf16_lossy(&new[new_range])));
        }
        steps.push(Step::Select(after.selection.clone()));
        return steps;
    };
    let hull = match &changed {
        Some((_, new_range)) => {
            composing.start.min(new_range.start)..composing.end.max(new_range.end)
        }
        None => composing.clone(),
    };
    let old_hull = hull.start..hull.end + old.len() - new.len();
    let selected = (after.selection.start >= composing.start
        && after.selection.end <= composing.end)
        .then(|| after.selection.start - composing.start..after.selection.end - composing.start);
    let composed = String::from_utf16_lossy(&new[composing.clone()]);
    if hull == composing {
        steps.push(Step::Mark(old_hull, composed, selected.clone()));
    } else {
        if marked {
            steps.push(Step::Unmark);
        }
        steps.push(Step::Replace(old_hull, String::from_utf16_lossy(&new[hull])));
        steps.push(Step::Mark(composing, composed, selected.clone()));
    }
    if selected.is_none() {
        steps.push(Step::Select(after.selection.clone()));
    }
    steps
}

/// Where `old` and `new` differ: the range of each between what both start and end
/// with, never splitting a surrogate pair; `None` when they are alike.
fn changed_ranges(old: &[u16], new: &[u16]) -> Option<(Range<usize>, Range<usize>)> {
    if old == new {
        return None;
    }
    let is_low = |unit: Option<&u16>| unit.is_some_and(|unit| (0xDC00..=0xDFFF).contains(unit));
    let mut prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    while prefix > 0 && (is_low(old.get(prefix)) || is_low(new.get(prefix))) {
        prefix -= 1;
    }
    let room = old.len().min(new.len()) - prefix;
    let mut suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    while suffix > 0 && (is_low(old.get(old.len() - suffix)) || is_low(new.get(new.len() - suffix))) {
        suffix -= 1;
    }
    Some((prefix..old.len() - suffix, prefix..new.len() - suffix))
}

/// Keep the original TextInput callback contract for clients without a platform
/// input handler: what the keyboard committed, with a backspace sentinel for each
/// character it deleted before; nothing of what it is still composing.
fn forward_legacy_text(before: &Mirror, after: &Mirror, mut dispatch: impl FnMut(&str)) {
    let (old, new) = (committed(before), committed(after));
    let Some((old_range, new_range)) = changed_ranges(&old, &new) else {
        return;
    };
    for _ in String::from_utf16_lossy(&old[old_range]).chars() {
        dispatch("\x08");
    }
    let inserted = String::from_utf16_lossy(&new[new_range]);
    if !inserted.is_empty() {
        dispatch(&inserted);
    }
}

/// The text of `mirror` without what is being composed.
fn committed(mirror: &Mirror) -> Vec<u16> {
    let mut text: Vec<u16> = mirror.text.encode_utf16().collect();
    if let Some(composing) = mirror.composing.clone().filter(|composing| composing.start <= composing.end && composing.end <= text.len()) {
        text.drain(composing);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::{changed_ranges, forward_legacy_text, steps, Mirror, Step};

    fn mirror(text: &str, cursor: usize, composing: Option<std::ops::Range<usize>>) -> Mirror {
        Mirror {
            text: text.into(),
            selection: cursor..cursor,
            composing,
        }
    }

    fn utf16(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn a_held_delete_removes_one_character_at_a_time() {
        let before = mirror("hello", 5, None);
        let after = mirror("hell", 4, None);
        assert_eq!(
            steps(&before, &after, false),
            vec![Step::Replace(4..5, String::new()), Step::Select(4..4)]
        );
    }

    #[test]
    fn composing_a_word_marks_it_and_committing_it_unmarks_it() {
        let before = mirror("say he", 6, Some(4..6));
        let after = mirror("say hel", 7, Some(4..7));
        assert_eq!(
            steps(&before, &after, true),
            vec![Step::Mark(4..6, "hel".into(), Some(3..3))]
        );
        let committed = mirror("say hello ", 10, None);
        assert_eq!(
            steps(&after, &committed, true),
            vec![Step::Unmark, Step::Replace(7..7, "lo ".into()), Step::Select(10..10)]
        );
    }

    #[test]
    fn a_word_taken_up_again_is_marked_where_it_is() {
        let before = mirror("say hello", 9, None);
        let after = mirror("say hello", 9, Some(4..9));
        assert_eq!(
            steps(&before, &after, false),
            vec![Step::Mark(4..9, "hello".into(), Some(5..5))]
        );
    }

    #[test]
    fn a_commit_before_a_new_composition_is_typed_then_the_rest_marked() {
        let before = mirror("hi", 2, Some(0..2));
        let after = mirror("hi th", 5, Some(3..5));
        assert_eq!(
            steps(&before, &after, true),
            vec![
                Step::Unmark,
                Step::Replace(2..2, " th".into()),
                Step::Mark(3..5, "th".into(), Some(2..2)),
            ]
        );
    }

    #[test]
    fn a_moved_cursor_is_only_selected() {
        let before = mirror("hello", 5, None);
        let after = mirror("hello", 2, None);
        assert_eq!(steps(&before, &after, false), vec![Step::Select(2..2)]);
    }

    #[test]
    fn changes_never_split_a_surrogate_pair() {
        assert_eq!(changed_ranges(&utf16("a😀"), &utf16("a😁")), Some((1..3, 1..3)));
        assert_eq!(changed_ranges(&utf16("😀b"), &utf16("😁b")), Some((0..2, 0..2)));
        assert_eq!(changed_ranges(&utf16("你😀好"), &utf16("你好")), Some((1..3, 1..1)));
        assert_eq!(changed_ranges(&utf16("same"), &utf16("same")), None);
    }

    #[test]
    fn legacy_inputs_receive_commits_and_backspace_sentinels() {
        let mut received = Vec::new();
        let states = [
            mirror("", 0, None),
            mirror("ni", 2, Some(0..2)),
            mirror("你", 1, None),
            mirror("你好", 2, None),
            mirror("", 0, None),
        ];
        for pair in states.windows(2) {
            forward_legacy_text(&pair[0], &pair[1], |text| received.push(text.to_owned()));
        }
        assert_eq!(received, vec!["你", "好", "\x08", "\x08"]);
    }
}
