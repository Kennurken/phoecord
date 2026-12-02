//! PhoeCord's settings pages as the client's elements (task 2.3.24): the [`Node`]s of
//! [`crate::ui::section`] drawn with PhoeCord's own `div`s ([`Builders::block`]: layout, colours,
//! a click) and the client's switch rows ([`crate::hooks::switch`]), after Vencord's pages:
//! cards with padding, a border and rounded corners, buttons as filled blocks.
//!
//! Without the style functions the blocks are unstyled and still clickable. The colours are
//! greys with an alpha, so they sit on a light theme as on a dark one; text without a colour of
//! its own takes the client's. A [`Node::Field`] is drawn as its text: there is no text input.
//!
//! **Not run on Phoenix** (2.5.1): none of this has been seen painted.

use super::abi::Memory;
use super::element::{Block, Builders, Child, Click, intern};
use super::input::{self, Fields};
use super::style::{Align, Border, Direction, Edges, Hsla, Length, Style};
use super::switch::Switches;
use crate::ui::section::{Button, ButtonTone, CardTone, FieldId, Node, Press};
use std::collections::HashMap;

/// The numbers the pages' clicks report: one for each distinct [`Press`], kept for the life of
/// the process.
#[derive(Default)]
pub struct Presses {
    all: Vec<Press>,
    keys: HashMap<Press, usize>,
    fields: HashMap<FieldId, usize>,
}

impl Presses {
    pub fn key(&mut self, press: &Press) -> usize {
        if let Some(key) = self.keys.get(press) {
            return *key;
        }
        let key = self.all.len();
        self.all.push(press.clone());
        self.keys.insert(press.clone(), key);
        key
    }

    /// The number of a text field's state, one for each distinct field (from 1), kept for the
    /// life of the process.
    pub fn field_key(&mut self, id: &FieldId) -> usize {
        let next = self.fields.len() + 1;
        *self.fields.entry(id.clone()).or_insert(next)
    }

    pub fn get(&self, key: usize) -> Option<&Press> {
        self.all.get(key)
    }
}

/// The switch rows of the pages report keys from here up, apart from the keys of the switches
/// on the account panel and the toolbox, which share the switch handler.
pub const SWITCH_KEYS: usize = 1 << 24;

const BLURPLE: u32 = 0x5865F2;
const RED: u32 = 0xDA373C;
const AMBER: u32 = 0xF0B232;
const GREY: u32 = 0x808080;
const MUTED_TEXT: u32 = 0x949BA4;
const ALERT_TEXT: u32 = 0xE5A50A;
const WHITE: u32 = 0xFFFFFF;

fn column(gap: f32) -> Style {
    Style {
        flex: Some(Direction::Column),
        gap: Some(gap),
        ..Style::default()
    }
}

fn row(gap: f32) -> Style {
    Style {
        flex: Some(Direction::Row),
        wrap: true,
        align: Some(Align::Center),
        gap: Some(gap),
        ..Style::default()
    }
}

fn card_style(tone: CardTone) -> Style {
    let (border, background) = match tone {
        CardTone::Plain => (Hsla::rgb(GREY, 0.3), Hsla::rgb(GREY, 0.08)),
        CardTone::Warning => (Hsla::rgb(AMBER, 0.8), Hsla::rgb(AMBER, 0.1)),
        CardTone::Active => (Hsla::rgb(BLURPLE, 1.0), Hsla::rgb(BLURPLE, 0.12)),
    };
    Style {
        padding: Some(Edges::all(12.0)),
        border: Some(Border {
            width: 1.0,
            color: border,
        }),
        background: Some(background),
        radius: Some(8.0),
        ..column(6.0)
    }
}

fn button_style(tone: ButtonTone) -> Style {
    let (background, text) = match tone {
        ButtonTone::Primary | ButtonTone::Selected => {
            (Hsla::rgb(BLURPLE, 1.0), Some(Hsla::rgb(WHITE, 1.0)))
        }
        ButtonTone::Danger => (Hsla::rgb(RED, 1.0), Some(Hsla::rgb(WHITE, 1.0))),
        ButtonTone::Plain => (Hsla::rgb(GREY, 0.25), None),
    };
    Style {
        padding: Some(Edges::xy(12.0, 6.0)),
        background: Some(background),
        text_color: text,
        text_size: Some(14.0),
        radius: Some(4.0),
        ..Style::default()
    }
}

fn text_style(size: Option<f32>, color: Option<u32>) -> Style {
    Style {
        text_size: size,
        text_color: color.map(|c| Hsla::rgb(c, 1.0)),
        ..Style::default()
    }
}

/// The client's text fields on a page being drawn.
pub struct InputDraw<'a> {
    pub mem: &'a dyn Memory,
    /// The draw the fields are part of.
    pub at: input::Draw,
    pub fields: &'a mut Fields,
    /// What the user typed since the last draw, by field, for the caller to act on.
    pub typed: Vec<(FieldId, String)>,
}

/// What a page is drawn with.
pub struct Draw<'a> {
    pub builders: &'a Builders,
    pub switches: &'a Switches,
    pub presses: &'a mut Presses,
    /// `None` when the client's text fields are not located: a field is drawn as its text.
    pub input: Option<InputDraw<'a>>,
}

impl Draw<'_> {
    /// The page: one column holding `nodes`.
    ///
    /// # Safety
    /// The builders' and switches' functions must be the client's own, and the call made on its
    /// UI thread inside a draw; the result must be used once, in that draw.
    pub unsafe fn page(&mut self, nodes: &[Node]) -> Option<Child> {
        let style = Style {
            padding: Some(Edges::xy(0.0, 8.0)),
            width: Some(Length::Fraction(1.0)),
            ..column(12.0)
        };
        // SAFETY: forwarded from the caller's contract.
        unsafe {
            let children = self.nodes(nodes);
            self.block(style, None, &children)
        }
    }

    /// # Safety
    /// As [`Draw::page`]; each [`Child::Ready`] in `children` is used here only.
    unsafe fn block(
        &mut self,
        style: Style,
        press: Option<&Press>,
        children: &[Child],
    ) -> Option<Child> {
        let click = match press {
            Some(press) => {
                let key = self.presses.key(press);
                Some(Click {
                    id: intern(&format!("phoecord-b{key}"))?,
                    key,
                })
            }
            None => None,
        };
        let block = Block {
            style,
            click,
            children,
            ..Block::default()
        };
        // SAFETY: forwarded from the caller's contract.
        unsafe { self.builders.block(&block) }
            .ok()
            .map(|built| built.element)
    }

    /// # Safety
    /// As [`Draw::page`].
    unsafe fn text(&mut self, text: &str, style: Style) -> Option<Child> {
        if text.is_empty() {
            return None;
        }
        let child = Child::Text(intern(text)?);
        if style == Style::default() {
            return Some(child);
        }
        // SAFETY: forwarded from the caller's contract.
        unsafe { self.block(style, None, &[child]) }
    }

    /// The client's text field of `id`, holding `value` when it is new; what the user typed is
    /// kept in [`InputDraw::typed`]. `None` without input states or when the field cannot be made.
    ///
    /// # Safety
    /// As [`Draw::page`].
    unsafe fn input_field(&mut self, id: &FieldId, value: &str) -> Option<Child> {
        let key = self.presses.field_key(id);
        let input = self.input.as_mut()?;
        let mut said = None;
        // SAFETY: forwarded from the caller's contract.
        let field = unsafe {
            self.builders.text_input(
                input.mem,
                &mut *input.fields,
                input.at,
                key,
                value,
                |text| said = Some(text.to_string()),
            )
        };
        if let Some(text) = said {
            input.typed.push((id.clone(), text));
        }
        field
    }

    /// # Safety
    /// As [`Draw::page`].
    unsafe fn nodes(&mut self, nodes: &[Node]) -> Vec<Child> {
        // SAFETY: forwarded from the caller's contract.
        nodes
            .iter()
            .filter_map(|node| unsafe { self.node(node) })
            .collect()
    }

    /// One node as an element; `None` for one that draws nothing, or whose strings or callback
    /// cannot be kept.
    ///
    /// # Safety
    /// As [`Draw::page`].
    unsafe fn node(&mut self, node: &Node) -> Option<Child> {
        // SAFETY (every call below): forwarded from the caller's contract.
        match node {
            Node::Title(t) => unsafe { self.text(t, text_style(Some(20.0), None)) },
            Node::Heading(t) => unsafe { self.text(t, text_style(Some(16.0), None)) },
            Node::Text(t) => unsafe { self.text(t, Style::default()) },
            Node::Muted(t) => unsafe { self.text(t, text_style(Some(13.0), Some(MUTED_TEXT))) },
            Node::Alert(t) => unsafe { self.text(t, text_style(None, Some(ALERT_TEXT))) },
            Node::Field { id, value, shown } => {
                if let Some(field) = unsafe { self.input_field(id, value) } {
                    // A new field starts empty: what it holds is said above it.
                    let now = unsafe { self.text(shown, text_style(Some(13.0), Some(MUTED_TEXT))) };
                    let children: Vec<Child> = now.into_iter().chain([field]).collect();
                    return unsafe { self.block(column(4.0), None, &children) };
                }
                let style = Style {
                    padding: Some(Edges::xy(10.0, 6.0)),
                    background: Some(Hsla::rgb(GREY, 0.15)),
                    radius: Some(4.0),
                    ..Style::default()
                };
                unsafe { self.text(shown, style) }
            }
            Node::NoInput(t) if self.input.is_none() => unsafe {
                self.text(t, text_style(Some(13.0), Some(MUTED_TEXT)))
            },
            Node::NoInput(_) => None,
            Node::Switch { label, on, press } => {
                let key = self.presses.key(press);
                let id = intern(&format!("phoecord-s{key}"))?;
                let label = intern(label)?;
                unsafe {
                    self.switches
                        .element(id, label, *on, SWITCH_KEYS + key)
                        .map(Child::Ready)
                }
            }
            Node::Buttons(buttons) => {
                let mut children = Vec::with_capacity(buttons.len());
                for Button { label, tone, press } in buttons {
                    let text = Child::Text(intern(label)?);
                    children
                        .extend(unsafe { self.block(button_style(*tone), Some(press), &[text]) });
                }
                unsafe { self.block(row(8.0), None, &children) }
            }
            Node::Swatches(colours) => {
                let mut children = Vec::with_capacity(colours.len());
                for c in colours {
                    let style = Style {
                        width: Some(Length::Px(20.0)),
                        height: Some(Length::Px(20.0)),
                        background: Some(Hsla {
                            h: c.h,
                            s: c.s,
                            l: c.l,
                            a: c.a,
                        }),
                        border: Some(Border {
                            width: 1.0,
                            color: Hsla::rgb(GREY, 0.5),
                        }),
                        radius: Some(4.0),
                        ..Style::default()
                    };
                    children.extend(unsafe { self.block(style, None, &[]) });
                }
                unsafe { self.block(row(6.0), None, &children) }
            }
            Node::Card {
                tone,
                press,
                children,
            } => {
                let children = unsafe { self.nodes(children) };
                unsafe { self.block(card_style(*tone), press.as_ref(), &children) }
            }
            Node::Columns(cards) => {
                let half = Style {
                    width: Some(Length::Fraction(0.5)),
                    shrink: Some(1.0),
                    ..column(0.0)
                };
                let mut halves = Vec::with_capacity(cards.len());
                for card in cards {
                    let inside = unsafe { self.node(card) }?;
                    halves.extend(unsafe { self.block(half, None, &[inside]) });
                }
                let both = Style {
                    flex: Some(Direction::Row),
                    gap: Some(12.0),
                    ..Style::default()
                };
                unsafe { self.block(both, None, &halves) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::element::stand_in::{self as elements, Call};
    use crate::hooks::switch::stand_in as switches;
    use crate::ui::section::FieldId;

    fn field(id: FieldId, value: &str, shown: &str) -> Vec<Node> {
        vec![
            Node::Field {
                id,
                value: value.into(),
                shown: shown.into(),
            },
            Node::NoInput("only shown here".into()),
        ]
    }

    #[test]
    fn a_field_is_a_text_input_with_what_it_holds_and_a_note_only_without_one() {
        use crate::hooks::input::{self, Fields};
        let builders = elements::BUILDERS;
        let mem = input::stand_in::All;
        // Without input states: the text shown, and the note.
        let mut presses = Presses::default();
        elements::take();
        let mut draw = Draw {
            builders: &builders,
            switches: &switches::SWITCHES,
            presses: &mut presses,
            input: None,
        };
        // SAFETY: the stand-ins.
        unsafe { draw.page(&field(FieldId::Upstream, "http://x", "http://x")) };
        assert_eq!(texts(&elements::take()), ["http://x", "only shown here"]);
        // With them: the field, what it holds now above it, no note; what is typed is returned.
        let mut fields = Fields::default();
        let mut presses = Presses::default();
        input::stand_in::STATES_MADE.with(|s| s.borrow_mut().clear());
        let mut draw = Draw {
            builders: &builders,
            switches: &switches::SWITCHES,
            presses: &mut presses,
            input: Some(InputDraw {
                mem: &mem,
                at: input::Draw {
                    app: 0xA99,
                    window: 0x31,
                },
                fields: &mut fields,
                typed: Vec::new(),
            }),
        };
        elements::take();
        // SAFETY: the stand-ins.
        unsafe { draw.page(&field(FieldId::Upstream, "http://x", "http://x")) };
        assert_eq!(texts(&elements::take()), ["http://x"]);
        assert_eq!(input::stand_in::made().len(), 1, "one state for the field");
        input::stand_in::type_into(0, "http://y");
        // SAFETY: the stand-ins.
        unsafe { draw.page(&field(FieldId::Upstream, "http://x", "http://x")) };
        let said = draw.input.take().map(|i| i.typed);
        assert_eq!(
            said,
            Some(vec![(FieldId::Upstream, "http://y".to_string())]),
            "what the user typed is handed back with the field's id"
        );
    }

    fn texts(calls: &[Call]) -> Vec<String> {
        calls
            .iter()
            .filter_map(|c| match c {
                Call::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    fn button(label: &str, press: Press) -> Button {
        Button {
            label: label.into(),
            tone: ButtonTone::Plain,
            press,
        }
    }

    #[test]
    fn every_node_is_drawn_and_each_clickable_one_gets_its_own_key() {
        let nodes = vec![
            Node::Title("Title".into()),
            Node::Muted("muted".into()),
            Node::Field {
                id: crate::ui::section::FieldId::Search,
                value: "typed".into(),
                shown: String::new(),
            },
            Node::Columns(vec![Node::Card {
                tone: CardTone::Plain,
                press: None,
                children: vec![Node::Switch {
                    label: "ClearURLs".into(),
                    on: true,
                    press: Press::Enable("clear_urls".into()),
                }],
            }]),
            Node::Buttons(vec![
                button("Export", Press::Export),
                button("Import", Press::Import),
            ]),
            Node::Card {
                tone: CardTone::Active,
                press: Some(Press::Theme("light".into())),
                children: vec![
                    Node::Alert("alert".into()),
                    Node::Swatches(vec![crate::theme::Hsla {
                        h: 0.0,
                        s: 0.0,
                        l: 1.0,
                        a: 1.0,
                    }]),
                ],
            },
        ];
        let builders = elements::BUILDERS;
        let mut presses = Presses::default();
        elements::take();
        switches::take();
        let mut draw = Draw {
            builders: &builders,
            switches: &switches::SWITCHES,
            presses: &mut presses,
            input: None,
        };
        // SAFETY: the builders and switches are the stand-ins.
        let page = unsafe { draw.page(&nodes) };
        assert!(matches!(page, Some(Child::Ready(_))));
        let calls = elements::take();
        assert_eq!(
            texts(&calls),
            ["Title", "muted", "Export", "Import", "alert"],
            "the empty field draws nothing"
        );
        let rows = switches::take();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].label.as_str(), rows[0].on), ("ClearURLs", true));
        let switch_key = presses.key(&Press::Enable("clear_urls".into()));
        assert_eq!(rows[0].id, format!("phoecord-s{switch_key}"));
        for press in [Press::Export, Press::Import, Press::Theme("light".into())] {
            let key = presses.key(&press);
            assert_eq!(presses.get(key), Some(&press));
        }
        assert_eq!(presses.get(4), None, "four clickable things, four keys");
    }
}
