//! [`crate::ui::kit`]'s nodes as the client's elements (task 2.4.9): every box is a `div` of
//! PhoeCord's own ([`Builders::block`]), every text a text element in a `div` that sets its size
//! and colour. Without the style functions the boxes are plain and the text unstyled; without
//! the click functions a box is not clickable (a caller that needs the click checks
//! [`Builders::clicks`] first and leaves the button out).
//!
//! **Not run on Phoenix** (2.5.1): none of this has been seen painted.

use super::element::{Block, Builders, Child, Click, Hover as BlockHover, intern};
use super::style::{Align, Border, Direction, Edges, Hsla, Justify, Length, Style};
use crate::ui::kit::{
    Axis, Boxed, CHIP_WIDTH, Hover, ICON_BUTTON, Node, Size, Surface, TYPING_INDENT, TYPING_LIFT,
    TYPING_LINE, Tone,
};

/// How opaque each surface's tint is.
/// The dark theme's popout colour: the client's theme is not known here.
const FLOATING_FILL: u32 = 0x232428;
const CARD_FILL: f32 = 0.06;
const CARD_EDGE: f32 = 0.22;
const QUOTE_FILL: f32 = 0.05;
const PILL_FILL: f32 = 0.16;
const BUTTON_FILL: f32 = 0.14;
const WASH_FILL: f32 = 0.08;

fn tint(tone: Tone, a: f32) -> Option<Hsla> {
    // The client's text colour is not known here: its tint is a neutral grey.
    Some(Hsla::rgb(tone.rgb().unwrap_or(0x808080), a))
}

fn ink(tone: Tone) -> Option<Hsla> {
    tone.rgb().map(|rgb| Hsla::rgb(rgb, 1.0))
}

/// The style of a box, without its motion.
pub fn surface_style(surface: Surface, axis: Axis, gap: f32) -> Style {
    let base = Style {
        flex: Some(match axis {
            Axis::Row => Direction::Row,
            Axis::Column => Direction::Column,
        }),
        align: matches!(axis, Axis::Row).then_some(Align::Center),
        gap: (gap > 0.0).then_some(gap),
        ..Style::default()
    };
    match surface {
        Surface::Plain => base,
        Surface::Inset => Style {
            padding: Some(Edges::xy(16.0, 8.0)),
            ..base
        },
        Surface::Floating => Style {
            padding: Some(Edges::xy(12.0, 10.0)),
            margin: Some(Edges::xy(0.0, 8.0)),
            background: Some(Hsla::rgb(FLOATING_FILL, 1.0)),
            border: tint(Tone::Muted, CARD_EDGE).map(|color| Border { width: 1.0, color }),
            radius: Some(8.0),
            ..base
        },
        Surface::Card(tone) => Style {
            padding: Some(Edges::xy(12.0, 8.0)),
            background: tint(tone, CARD_FILL),
            border: tint(tone, CARD_EDGE).map(|color| Border { width: 1.0, color }),
            radius: Some(8.0),
            ..base
        },
        Surface::Quote(tone) => Style {
            padding: Some(Edges {
                top: 4.0,
                right: 8.0,
                bottom: 4.0,
                left: 10.0,
            }),
            background: tint(tone, QUOTE_FILL),
            radius: Some(4.0),
            ..base
        },
        Surface::Pill(tone) => Style {
            padding: Some(Edges::xy(6.0, 1.0)),
            background: tint(tone, PILL_FILL),
            text_color: ink(tone),
            radius: Some(8.0),
            ..base
        },
        Surface::Button(tone) => Style {
            padding: Some(Edges::xy(8.0, 3.0)),
            background: tint(tone, BUTTON_FILL),
            text_color: ink(tone),
            radius: Some(4.0),
            pointer: true,
            ..base
        },
        Surface::Chip => Style {
            width: Some(Length::Px(CHIP_WIDTH)),
            padding: Some(Edges::xy(2.0, 3.0)),
            justify: Some(Justify::Center),
            background: tint(Tone::Muted, BUTTON_FILL),
            radius: Some(8.0),
            pointer: true,
            ..base
        },
        Surface::IconButton => Style {
            width: Some(Length::Px(ICON_BUTTON)),
            height: Some(Length::Px(ICON_BUTTON)),
            align: Some(Align::Center),
            justify: Some(Justify::Center),
            radius: Some(4.0),
            shrink: Some(0.0),
            pointer: true,
            ..base
        },
        Surface::IconSwitch(tone) => Style {
            width: Some(Length::Px(ICON_BUTTON)),
            height: Some(Length::Px(ICON_BUTTON)),
            align: Some(Align::Center),
            justify: Some(Justify::Center),
            radius: Some(4.0),
            shrink: Some(0.0),
            pointer: true,
            background: tint(tone, 1.0),
            ..base
        },
        Surface::RailIcon => Style {
            width: Some(Length::Px(ICON_BUTTON)),
            height: Some(Length::Px(ICON_BUTTON)),
            align: Some(Align::Center),
            justify: Some(Justify::Center),
            background: tint(Tone::Muted, BUTTON_FILL),
            radius: Some(ICON_BUTTON / 2.0),
            shrink: Some(0.0),
            pointer: true,
            ..base
        },
        Surface::Centered => Style {
            align: Some(Align::Center),
            ..base
        },
        Surface::Link(tone) => Style {
            text_color: ink(tone),
            pointer: true,
            ..base
        },
        Surface::TypingLine => Style {
            align: Some(Align::Center),
            height: Some(Length::Px(TYPING_LINE)),
            max_height: Some(Length::Px(TYPING_LINE)),
            // Native line has a clear gap above the composer: lift ours by it.
            margin: Some(Edges {
                top: 0.0,
                right: 0.0,
                bottom: TYPING_LIFT,
                left: TYPING_INDENT,
            }),
            ..base
        },
        Surface::Dot { tone, size } => Style {
            width: Some(Length::Px(size)),
            height: Some(Length::Px(size)),
            radius: Some(size / 2.0),
            background: tint(tone, 1.0),
            shrink: Some(0.0),
            ..base
        },
        Surface::Backing(tone) => Style {
            padding: Some(Edges::xy(3.0, 3.0)),
            background: tint(tone, 1.0),
            radius: Some(6.0),
            ..base
        },
        Surface::Wash(tone) => Style {
            background: tint(tone, WASH_FILL),
            radius: Some(4.0),
            ..base
        },
    }
}

/// The style of a box with this frame's motion: the opacity, and the offset as a top margin
/// taken back at the bottom, so what follows does not move.
pub fn boxed_style(b: &Boxed) -> Style {
    let mut style = surface_style(b.surface, b.axis, b.gap);
    let opacity = b.motion.opacity * b.dim;
    if opacity < 1.0 {
        style.opacity = Some(opacity);
    }
    if b.motion.offset != 0.0 {
        style.margin = Some(Edges {
            top: b.motion.offset,
            right: 0.0,
            bottom: -b.motion.offset,
            left: 0.0,
        });
    }
    if b.fill {
        style.width = Some(Length::Fraction(1.0));
    }
    style.wrap |= b.wrap;
    style
}

/// The style of a text node.
pub fn text_style(tone: Tone, size: Size) -> Style {
    Style {
        text_size: Some(size.px()),
        text_color: ink(tone),
        ..Style::default()
    }
}

/// Draws nodes with the client's functions.
pub struct KitDraw<'a> {
    pub builders: &'a Builders,
    /// What every click key of the tree is added to (`hooks::click::route`).
    pub key_base: usize,
}

impl KitDraw<'_> {
    /// `node` as one element; `None` when nothing could be made (a text the string store has no
    /// room for, the client's text element missing).
    ///
    /// # Safety
    /// As [`Builders::block`]: the functions are the client's own, called on its UI thread
    /// during a draw.
    pub unsafe fn draw(&self, node: &Node) -> Option<Child> {
        match node {
            Node::Text { text, tone, size } => {
                let text = intern(text)?;
                let children = [Child::Text(text)];
                let block = Block {
                    style: text_style(*tone, *size),
                    children: &children,
                    ..Block::default()
                };
                // SAFETY: forwarded from the caller's contract.
                unsafe { self.builders.block(&block) }
                    .ok()
                    .map(|b| b.element)
            }
            Node::Image { url, width, height } => {
                // SAFETY: forwarded from the caller's contract.
                unsafe { self.builders.image(url, *width, *height) }
            }
            Node::Icon {
                path,
                size,
                color,
                text,
            } => {
                // SAFETY: forwarded from the caller's contract.
                unsafe { self.builders.icon(path, *size, *color) }.or_else(|| {
                    // SAFETY: as above.
                    unsafe {
                        self.draw(&Node::Text {
                            text: text.clone(),
                            tone: Tone::Muted,
                            size: Size::Caption,
                        })
                    }
                })
            }
            Node::Box(b) => {
                let mut children = Vec::with_capacity(b.children.len() + 1);
                if let Surface::Quote(tone) = b.surface {
                    let bar = Block {
                        style: Style {
                            width: Some(Length::Px(2.0)),
                            height: Some(Length::Fraction(1.0)),
                            background: tint(tone, 0.9),
                            radius: Some(1.0),
                            shrink: Some(0.0),
                            ..Style::default()
                        },
                        ..Block::default()
                    };
                    // SAFETY: forwarded from the caller's contract.
                    if let Ok(bar) = unsafe { self.builders.block(&bar) } {
                        children.push(bar.element);
                    }
                }
                for child in &b.children {
                    // SAFETY: forwarded from the caller's contract.
                    if let Some(made) = unsafe { self.draw(child) } {
                        children.push(made);
                    }
                }
                let click = b.press.as_ref().and_then(|press| {
                    Some(Click {
                        id: intern(&press.id)?,
                        key: self.key_base + press.key,
                    })
                });
                let mut style = boxed_style(b);
                if let Surface::Quote(_) = b.surface {
                    // The bar is a child: the quote lays out as a row.
                    style.flex = Some(Direction::Row);
                    style.align = Some(Align::Stretch);
                    style.gap = Some(8.0);
                }
                let hover = match b.hover {
                    Hover::None => BlockHover::None,
                    Hover::Group(name) => BlockHover::Group(name),
                    Hover::Reveal { group, until } => BlockHover::Reveal { group, until },
                };
                let block = Block {
                    style,
                    click,
                    children: &children,
                    hover,
                    id: None,
                };
                // SAFETY: forwarded from the caller's contract; each child is used once.
                unsafe { self.builders.block(&block) }
                    .ok()
                    .map(|b| b.element)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::kit::Press;
    use crate::ui::motion::Entrance;

    #[test]
    fn a_pill_is_a_tinted_capsule_with_ink_of_its_tone() {
        let s = surface_style(Surface::Pill(Tone::Danger), Axis::Row, 4.0);
        assert_eq!(s.background, Some(Hsla::rgb(0xF23F43, PILL_FILL)));
        assert_eq!(s.text_color, Some(Hsla::rgb(0xF23F43, 1.0)));
        assert_eq!(s.radius, Some(8.0));
        assert_eq!(s.align, Some(Align::Center));
    }

    #[test]
    fn a_dot_is_round_and_does_not_shrink() {
        let s = surface_style(
            Surface::Dot {
                tone: Tone::Success,
                size: 8.0,
            },
            Axis::Row,
            0.0,
        );
        assert_eq!(s.width, Some(Length::Px(8.0)));
        assert_eq!(s.radius, Some(4.0));
        assert_eq!(s.shrink, Some(0.0));
        assert_eq!(s.gap, None);
    }

    #[test]
    fn motion_is_an_opacity_and_a_margin_that_keeps_the_layout() {
        let node = Node::pill("x", Tone::Accent)
            .motion(Entrance {
                opacity: 0.5,
                offset: 3.0,
            })
            .dim(0.6)
            .fill();
        let s = boxed_style(node.boxed().unwrap());
        assert!((s.opacity.unwrap() - 0.3).abs() < 1e-6);
        assert_eq!(
            s.margin,
            Some(Edges {
                top: 3.0,
                right: 0.0,
                bottom: -3.0,
                left: 0.0
            })
        );
        assert_eq!(s.width, Some(Length::Fraction(1.0)));
        let settled = Node::pill("x", Tone::Accent);
        let s = boxed_style(settled.boxed().unwrap());
        assert_eq!((s.opacity, s.margin), (None, None));
    }

    #[test]
    fn a_button_has_the_pointer_and_text_the_clients_colour_by_default() {
        let b = Node::button(
            "Go",
            Tone::Accent,
            Press {
                id: "g".into(),
                key: 0,
            },
        );
        assert!(boxed_style(b.boxed().unwrap()).pointer);
        assert_eq!(text_style(Tone::Text, Size::Body).text_color, None);
        assert_eq!(text_style(Tone::Text, Size::Body).text_size, Some(14.0));
    }

    #[test]
    fn a_picture_is_the_clients_image_element_or_nothing() {
        use crate::hooks::element::stand_in::BUILDERS;
        let node = Node::image(
            "https://cdn.discordapp.com/emojis/1.webp?size=64",
            32.0,
            32.0,
        );
        let with = Builders {
            images: Some(crate::hooks::image::stand_in::IMAGES),
            ..BUILDERS
        };
        crate::hooks::image::stand_in::take();
        let draw = KitDraw {
            builders: &with,
            key_base: 0,
        };
        // SAFETY: the stand-in builders.
        assert!(matches!(unsafe { draw.draw(&node) }, Some(Child::Ready(_))));
        let seen = crate::hooks::image::stand_in::take();
        assert_eq!(seen.built[0].3, [32.0, 32.0]);
        let without = KitDraw {
            builders: &BUILDERS,
            key_base: 0,
        };
        // SAFETY: as above.
        assert!(unsafe { without.draw(&node) }.is_none());
    }
}
