use super::{kit::row, locale::t, style};
use gpui::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px, svg,
};
use gpui_component::{
    ActiveTheme as _,
    input::{Input, InputEvent, InputState},
};
use regex::{Regex, RegexBuilder};
use std::sync::OnceLock;

#[derive(Default, Clone)]
pub(super) enum Filter {
    #[default]
    All,
    Plain {
        query: String,
        case_sensitive: bool,
        highlight: OnceLock<Option<Regex>>,
    },
    Pattern(Regex),
    Invalid,
}

impl Filter {
    fn compile(query: &str, case: bool, word: bool, regex: bool) -> Self {
        if query.is_empty() {
            return Self::All;
        }
        if !word && !regex {
            return Self::plain(query, case);
        }
        let pattern = if regex {
            query.to_owned()
        } else {
            format!(r"\b{}\b", regex::escape(query))
        };
        RegexBuilder::new(&pattern)
            .case_insensitive(!case)
            .build()
            .map_or(Self::Invalid, Self::Pattern)
    }

    pub(super) fn plain(query: &str, case_sensitive: bool) -> Self {
        Self::Plain {
            query: if case_sensitive {
                query.to_owned()
            } else {
                query.to_lowercase()
            },
            case_sensitive,
            highlight: OnceLock::new(),
        }
    }

    // Only Logs needs highlighted byte offsets. Searches in the other views stay literal.
    pub(super) fn highlight_pattern(&self) -> Option<&Regex> {
        match self {
            Self::Plain {
                query,
                case_sensitive: false,
                highlight,
            } => highlight
                .get_or_init(|| {
                    RegexBuilder::new(&regex::escape(query))
                        .case_insensitive(true)
                        .build()
                        .ok()
                })
                .as_ref(),
            Self::Pattern(pattern) => Some(pattern),
            _ => None,
        }
    }

    pub(super) const fn is_active(&self) -> bool {
        !matches!(self, Self::All)
    }

    pub(super) const fn is_invalid(&self) -> bool {
        matches!(self, Self::Invalid)
    }

    pub(super) fn match_ranges(&self, text: &str) -> Vec<std::ops::Range<usize>> {
        match self {
            Self::All | Self::Invalid => Vec::new(),
            Self::Plain { query, .. } if query.is_empty() => Vec::new(),
            Self::Plain {
                query,
                case_sensitive: true,
                ..
            } => text
                .match_indices(query)
                .map(|(start, matched)| start..start + matched.len())
                .collect(),
            Self::Plain {
                query,
                case_sensitive: false,
                ..
            } if text.is_ascii() && query.is_ascii() => {
                let needle = query.as_bytes();
                let hay = text.as_bytes();
                let mut ranges = Vec::new();
                let mut pos = 0;
                while pos + needle.len() <= hay.len() {
                    if hay[pos..pos + needle.len()].eq_ignore_ascii_case(needle) {
                        ranges.push(pos..pos + needle.len());
                        pos += needle.len();
                    } else {
                        pos += 1;
                    }
                }
                ranges
            }
            Self::Plain { .. } | Self::Pattern(_) => self.highlight_pattern().map_or_default(|pattern| {
                pattern
                    .find_iter(text)
                    .filter(|m| !m.is_empty())
                    .map(|m| m.range())
                    .collect()
            }),
        }
    }

    pub(super) fn matches(&self, text: &str) -> bool {
        match self {
            Self::All => true,
            Self::Plain { query, .. } if query.is_empty() => true,
            Self::Plain {
                query,
                case_sensitive: true,
                ..
            } => text.contains(query),
            Self::Plain {
                query,
                case_sensitive: false,
                ..
            } if text.is_ascii() && query.is_ascii() => text
                .as_bytes()
                .windows(query.len())
                .any(|part| part.eq_ignore_ascii_case(query.as_bytes())),
            Self::Plain { query, .. } => text.to_lowercase().contains(query),
            Self::Pattern(pattern) => pattern.is_match(text),
            Self::Invalid => false,
        }
    }
}

pub(super) struct Search {
    input: Entity<InputState>,
    options: [bool; 3],
    invalid: bool,
}

impl EventEmitter<Filter> for Search {}

impl Search {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("shared.placeholders.filter"))
                .clean_on_escape()
        });
        cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.changed(cx);
            }
        })
        .detach();
        Self {
            input,
            options: [false; 3],
            invalid: false,
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.focus_view(&self.input, window);
    }

    pub(super) fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.options = [false; 3];
        self.invalid = false;
        if !self.input.read(cx).value().is_empty() {
            self.input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.changed(cx);
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        let [case, word, regex] = self.options;
        let filter = Filter::compile(&self.input.read(cx).value(), case, word, regex);
        self.invalid = matches!(filter, Filter::Invalid);
        cx.emit(filter);
        cx.notify();
    }
}

impl Render for Search {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let labels = [
            ("match_case", t!("shared.placeholders.matchCase")),
            ("match_whole_word", t!("shared.placeholders.matchWholeWord")),
            ("use_regular_expression", t!("shared.placeholders.useRegex")),
        ];
        let active = cx.theme().primary;
        let actions = row()
            .gap_0()
            .children(labels.into_iter().enumerate().map(|(i, (name, title))| {
                let color = if self.options[i] {
                    active
                } else {
                    cx.theme().muted_foreground
                };
                div()
                    .id(("search-option", i))
                    .w(px(24.))
                    .h(px(24.))
                    .cursor_pointer()
                    .child(
                        svg()
                            .path(format!("interface/component/{name}.svg"))
                            .size(px(24.))
                            .text_color(color),
                    )
                    .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(title.clone()).build(window, cx))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.options[i] = !view.options[i];
                        if i == 1 && view.options[i] {
                            view.options[2] = false;
                        }
                        if i == 2 && view.options[i] {
                            view.options[1] = false;
                        }
                        view.changed(cx);
                    }))
            }));
        row()
            .gap_1()
            .w_full()
            .h(px(34.))
            .px(px(9.))
            .pr(px(4.))
            .rounded(px(4.))
            .border_1()
            .border_color(if self.invalid {
                cx.theme().danger
            } else {
                cx.theme().input
            })
            .when(!cx.theme().is_dark(), |bar| bar.bg(cx.theme().background))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.input)
                        .appearance(false)
                        .bordered(false)
                        .h(px(32.))
                        .text_size(px(16.))
                        .cleanable(true),
                ),
            )
            .when(self.invalid, |bar| {
                bar.child(
                    div()
                        .text_size(px(style::TEXT_SM))
                        .text_color(cx.theme().danger)
                        .child(t!("shared.validation.invalidRegex")),
                )
            })
            .child(actions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn treats_literal_and_regex_search_differently() {
        assert!(Filter::compile("Example.com", false, true, false).matches("www.example.com"));
        assert!(!Filter::compile("Example.com", true, false, false).matches("example.com"));
        assert!(!Filter::compile("x.y", false, false, false).matches("x-y"));
        assert!(Filter::compile("x.y", false, false, true).matches("x-y"));
        assert!(matches!(Filter::compile("[", false, false, true), Filter::Invalid));
    }

    #[test]
    fn unicode_highlights_reuse_one_pattern_across_rows() -> anyhow::Result<()> {
        let filter = Filter::compile("É.Σ", false, false, false);
        let pattern = filter
            .highlight_pattern()
            .ok_or_else(|| anyhow::anyhow!("missing literal pattern"))?;
        for _ in 0..3 {
            assert_eq!(filter.match_ranges("🙂é.ς É.σ éXΣ"), [4..9, 10..15]);
            assert_eq!(filter.match_ranges("É.Σé.σ"), [0..5, 5..10]);
            assert!(
                filter
                    .highlight_pattern()
                    .is_some_and(|next| std::ptr::eq(pattern, next))
            );
        }
        let ascii = Filter::compile("k", false, false, false);
        assert_eq!(ascii.match_ranges("K k K"), [0..3, 4..5, 6..7]);
        Ok(())
    }

    #[test]
    fn match_ranges_returns_valid_utf8_offsets() {
        assert!(Filter::All.match_ranges("hello").is_empty());
        assert!(
            Filter::compile("[", false, false, true)
                .match_ranges("hello")
                .is_empty()
        );
        assert_eq!(
            Filter::compile("ab", false, false, false).match_ranges("ABxxaBab"),
            vec![0..2, 4..6, 6..8]
        );
        assert_eq!(
            Filter::compile("ab", true, false, false).match_ranges("ABxxab"),
            vec![4..6]
        );
        assert_eq!(
            Filter::compile(r"\d+", false, false, true).match_ranges("p12:q345"),
            vec![1..3, 5..8]
        );
        // Turkish dotted I changes byte length when lowercased, so regex offsets stay exact.
        let unicode = "İzmir İ";
        let ranges = Filter::compile("i", false, false, false).match_ranges(unicode);
        assert!(!ranges.is_empty());
        for range in ranges {
            assert!(unicode.is_char_boundary(range.start));
            assert!(unicode.is_char_boundary(range.end));
        }
    }
}
