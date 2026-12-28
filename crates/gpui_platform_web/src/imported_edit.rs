//! Recovers the edit a browser made to the mirror element from its value before and after.

/// An edit relative to the selection it was made with, in UTF-16 code units.
#[derive(Debug, PartialEq)]
pub(crate) struct ImportedEdit {
    /// How much was removed before the selection.
    pub(crate) removed_before_selection: usize,
    /// How much was removed after the selection.
    pub(crate) removed_after_selection: usize,
    /// What stands in place of that and of the selection.
    pub(crate) text: String,
}

impl ImportedEdit {
    /// The edit that made `new` of `old`, whose selection was `selection`; `caret` is where it is now.
    pub(crate) fn between(
        old: &str,
        new: &str,
        (selection_start, selection_end): (usize, usize),
        caret: Option<usize>,
    ) -> Self {
        let old: Vec<u16> = old.encode_utf16().collect();
        let new: Vec<u16> = new.encode_utf16().collect();
        let selection_end = selection_end.min(old.len());
        let selection_start = selection_start.min(selection_end);

        // A prefix/suffix diff is ambiguous when the inserted text
        // shares characters with what follows it (inserting "pactor "
        // before "pact" also reads as inserting "or pact" four units
        // later). The edit's true position is not ambiguous: the browser
        // leaves the caret at the end of an IME edit, so the suffix is
        // anchored as "everything after the post-edit caret", and the
        // prefix is capped to fit. Greedy matching is only a fallback
        // for edits where the anchored suffix doesn't verify.
        let anchored_suffix =
            caret
                .map(|caret| new.len().saturating_sub(caret))
                .filter(|&length| {
                    length <= old.len() && old[old.len() - length..] == new[new.len() - length..]
                });
        let suffix = anchored_suffix.unwrap_or_else(|| {
            old.iter()
                .rev()
                .zip(new.iter().rev())
                .take_while(|(old, new)| old == new)
                .count()
        });
        // The edit replaces the whole selection. Where the new text begins
        // or ends like the selected one ("cherry" typed over "cat"), those
        // units are part of what was inserted and not of what was kept.
        let suffix = suffix.min(old.len() - selection_end);
        let prefix = old
            .iter()
            .zip(&new)
            .take_while(|(old, new)| old == new)
            .count()
            .min(old.len() - suffix)
            .min(new.len().saturating_sub(suffix))
            .min(selection_start);

        Self {
            removed_before_selection: selection_start - prefix,
            removed_after_selection: old.len() - suffix - selection_end,
            text: String::from_utf16_lossy(&new[prefix..new.len() - suffix]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(before: usize, after: usize, text: &str) -> ImportedEdit {
        ImportedEdit {
            removed_before_selection: before,
            removed_after_selection: after,
            text: text.to_owned(),
        }
    }

    #[test]
    fn text_over_a_selection_that_begins_alike_is_whole() {
        let of = |old: &str, new: &str| {
            let (old_length, new_length) = (old.encode_utf16().count(), new.encode_utf16().count());
            ImportedEdit::between(old, new, (0, old_length), Some(new_length))
        };
        assert_eq!(of("cat", "cherry"), edit(0, 0, "cherry"));
        assert_eq!(of("cat", "ca"), edit(0, 0, "ca"));
        assert_eq!(of("größe", "grün"), edit(0, 0, "grün"));
        // Only a part is selected: "a [cat] b".
        assert_eq!(
            ImportedEdit::between("a cat b", "a cherry b", (2, 5), Some(8)),
            edit(0, 0, "cherry")
        );
    }

    #[test]
    fn text_over_a_selection_that_ends_alike_is_whole() {
        for caret in [Some(4), None] {
            assert_eq!(
                ImportedEdit::between("a cat", "a at", (2, 5), caret),
                edit(0, 0, "at")
            );
        }
    }

    #[test]
    fn an_insertion_is_where_the_caret_was() {
        assert_eq!(
            ImportedEdit::between("pact", "pactor pact", (0, 0), Some(7)),
            edit(0, 0, "pactor ")
        );
    }

    #[test]
    fn what_a_keyboard_removes_around_the_caret_is_told() {
        // Backspace, and a word put right behind the caret.
        assert_eq!(
            ImportedEdit::between("word", "wor", (4, 4), Some(3)),
            edit(1, 0, "")
        );
        assert_eq!(
            ImportedEdit::between("teh end", "the end", (3, 3), Some(3)),
            edit(2, 0, "he")
        );
        // Delete.
        assert_eq!(
            ImportedEdit::between("word", "wrd", (1, 1), Some(1)),
            edit(0, 1, "")
        );
    }
}
