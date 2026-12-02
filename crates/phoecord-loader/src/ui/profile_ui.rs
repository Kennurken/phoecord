//! The profile's PhoeCord sections drawn with the UI kit (task 2.4.9): the part that does not
//! depend on GPUI. [`nodes`] turns [`Facts`] and the [`Section`]s of `ui::profile` into
//! [`Node`]s: a small heading per section, then
//!
//! * PlatformIndicators: a pill per platform, its status as a coloured dot (online green, idle
//!   yellow, do not disturb red), as Vencord's indicators;
//! * PermissionsViewer: the owner badge and a chip per permission, Administrator in red; past
//!   [`PERMISSIONS_SHOWN`] the rest behind "+N more";
//! * ViewIcons: a button per picture, which opens it at full size;
//! * every other section: its rows, the text and a muted detail.
//!
//! Each section fades in and slides into place a little after the one above it.

use super::actions::Actions;
use super::kit::{Node, Press, Size, Surface, Tone};
use super::motion::{ENTER, Entrance, Key, Motions};
use super::profile::{Action, Facts, Platform, Section, Status};
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// How many permission chips show before "+N more".
pub const PERMISSIONS_SHOWN: usize = 12;
/// How much later each section starts entering than the one above it.
const STAGGER: Duration = Duration::from_millis(45);
/// `ADMINISTRATOR`.
const ADMINISTRATOR: u8 = 3;

/// The keys of these strings, so a test can check both languages have them.
pub const KEYS: &[&str] = &["phoenix-profile-more", "phoenix-profile-less"];

/// What a click on the profile does.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ProfileAction {
    OpenUrl(String),
    /// Show all of a section of a user, or fold it again.
    Expand {
        plugin: &'static str,
        user: u64,
    },
}

/// What the user unfolded.
#[derive(Default)]
pub struct ProfileState {
    expanded: HashSet<(&'static str, u64)>,
}

impl ProfileState {
    pub fn toggle(&mut self, plugin: &'static str, user: u64) {
        if !self.expanded.remove(&(plugin, user)) {
            self.expanded.insert((plugin, user));
        }
    }

    pub fn is_expanded(&self, plugin: &'static str, user: u64) -> bool {
        self.expanded.contains(&(plugin, user))
    }
}

/// What the nodes are made with, for one draw.
pub struct Ctx<'a> {
    pub motions: &'a mut Motions,
    pub actions: &'a mut Actions<ProfileAction>,
    pub now: Instant,
    /// A string of PhoeCord's bundle with its values.
    pub ui: super::profile::Ui<'a>,
    pub clickable: bool,
}

impl Ctx<'_> {
    fn press(&mut self, id: String, action: ProfileAction) -> Press {
        Press {
            id,
            key: self.actions.key(&action),
        }
    }

    /// The entrance of a section `index` places down.
    fn entrance(&mut self, user: u64, index: usize) -> Entrance {
        if !self.motions.animates() {
            return Entrance::SETTLED;
        }
        let key = Key::new("pf-section", user, index as u64);
        let delay = STAGGER * index as u32;
        let elapsed = self.motions.elapsed(key, self.now);
        let end = self.now + (delay + ENTER.duration).saturating_sub(elapsed);
        self.motions.hold(end);
        Entrance::at(ENTER.at(elapsed.saturating_sub(delay)))
    }
}

fn status_tone(status: Status) -> Tone {
    match status {
        Status::Online => Tone::Success,
        Status::Idle => Tone::Warning,
        Status::DoNotDisturb => Tone::Danger,
    }
}

fn glyph(platform: Platform) -> &'static str {
    match platform {
        Platform::Desktop => "🖥",
        Platform::Mobile => "📱",
        Platform::Web => "🌐",
        Platform::Embedded => "🎮",
        Platform::Vr => "🥽",
    }
}

/// The profile's sections of `user` as nodes, in order.
pub fn nodes(
    user: u64,
    facts: &Facts,
    sections: &[Section],
    state: &ProfileState,
    ctx: &mut Ctx<'_>,
) -> Vec<Node> {
    let mut out = Vec::with_capacity(sections.len());
    for (index, section) in sections.iter().enumerate() {
        let body = match section.plugin {
            "platform_indicators" => platforms(facts, section, ctx),
            "permissions_viewer" => permissions(user, facts, section, state, ctx),
            "view_icons" => pictures(user, section, ctx),
            _ => rows(section),
        };
        if body.is_empty() {
            continue;
        }
        let heading = Node::text(section.title.to_uppercase(), Tone::Muted, Size::Caption);
        let block = Node::column(6.0, vec![heading, Node::row(6.0, body).wrap_children()]);
        let entrance = ctx.entrance(user, index);
        out.push(block.motion(entrance));
    }
    out
}

fn platforms(facts: &Facts, section: &Section, _ctx: &mut Ctx<'_>) -> Vec<Node> {
    facts
        .platforms
        .iter()
        .zip(&section.rows)
        .map(|(&(platform, status), row)| {
            let tone = status_tone(status);
            Node::row(
                6.0,
                vec![
                    Node::dot(tone, 8.0),
                    Node::text(
                        format!("{} {}", glyph(platform), row.text),
                        Tone::Text,
                        Size::Small,
                    ),
                ],
            )
            .surface(Surface::Pill(tone))
        })
        .collect()
}

fn permissions(
    user: u64,
    facts: &Facts,
    section: &Section,
    state: &ProfileState,
    ctx: &mut Ctx<'_>,
) -> Vec<Node> {
    let mut out = Vec::new();
    let mut rows = section.rows.iter();
    if facts.owner
        && let Some(owner) = rows.next()
    {
        out.push(Node::pill(format!("👑 {}", owner.text), Tone::Warning));
    }
    let granted: Vec<_> = rows.zip(&facts.permissions).collect();
    let expanded = state.is_expanded("permissions_viewer", user);
    let shown = if expanded {
        granted.len()
    } else {
        granted.len().min(PERMISSIONS_SHOWN)
    };
    for (row, permission) in &granted[..shown] {
        let tone = if permission.bit == ADMINISTRATOR {
            Tone::Danger
        } else {
            Tone::Muted
        };
        out.push(Node::pill(row.text.clone(), tone));
    }
    if granted.len() > PERMISSIONS_SHOWN && ctx.clickable {
        let rest = (granted.len() - PERMISSIONS_SHOWN).to_string();
        let label = if expanded {
            (ctx.ui)("phoenix-profile-less", &[])
        } else {
            (ctx.ui)("phoenix-profile-more", &[("count", &rest)])
        };
        let press = ctx.press(
            format!("pc-pf-perm-{user}"),
            ProfileAction::Expand {
                plugin: "permissions_viewer",
                user,
            },
        );
        out.push(Node::link(label, Tone::Accent, press));
    }
    out
}

fn pictures(user: u64, section: &Section, ctx: &mut Ctx<'_>) -> Vec<Node> {
    if !ctx.clickable {
        return Vec::new();
    }
    section
        .rows
        .iter()
        .enumerate()
        .filter_map(|(i, row)| match &row.action {
            Some(Action::OpenUrl(url)) => {
                let press = ctx.press(
                    format!("pc-pf-pic-{user}-{i}"),
                    ProfileAction::OpenUrl(url.clone()),
                );
                Some(Node::button(format!("🖼 {}", row.text), Tone::Accent, press))
            }
            _ => None,
        })
        .collect()
}

fn rows(section: &Section) -> Vec<Node> {
    let lines = section
        .rows
        .iter()
        .map(|row| {
            let mut parts = vec![Node::text(row.text.clone(), Tone::Text, Size::Small)];
            if let Some(detail) = &row.detail {
                parts.push(Node::text(detail.clone(), Tone::Muted, Size::Caption));
            }
            Node::row(6.0, parts)
        })
        .collect();
    vec![Node::column(4.0, lines)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::profile::{Permission, Row, sections};

    struct Fixture {
        motions: Motions,
        actions: Actions<ProfileAction>,
    }

    fn keys(key: &str, args: &[(&str, &str)]) -> String {
        args.iter()
            .fold(key.to_string(), |s, (k, v)| format!("{s} {k}={v}"))
    }

    fn draw(f: &mut Fixture, facts: &Facts, state: &ProfileState, now: Instant) -> Vec<Node> {
        let all = sections(facts, &keys, &|_| true);
        let mut ctx = Ctx {
            motions: &mut f.motions,
            actions: &mut f.actions,
            now,
            ui: &keys,
            clickable: true,
        };
        nodes(7, facts, &all, state, &mut ctx)
    }

    fn fixture(frames: bool) -> Fixture {
        Fixture {
            motions: Motions::new(frames),
            actions: Actions::default(),
        }
    }

    #[test]
    fn platforms_are_pills_with_a_status_dot() {
        let facts = Facts {
            platforms: vec![
                (Platform::Desktop, Status::Online),
                (Platform::Mobile, Status::DoNotDisturb),
            ],
            ..Facts::default()
        };
        let out = draw(
            &mut fixture(false),
            &facts,
            &ProfileState::default(),
            Instant::now(),
        );
        assert_eq!(out.len(), 1);
        let body = &out[0].boxed().unwrap().children[1];
        let pills = &body.boxed().unwrap().children;
        let surfaces: Vec<_> = pills.iter().map(|p| p.boxed().unwrap().surface).collect();
        assert_eq!(
            surfaces,
            [Surface::Pill(Tone::Success), Surface::Pill(Tone::Danger)]
        );
        assert_eq!(
            out[0].texts(),
            [
                "PHOENIX-PROFILE-PLATFORMS",
                "🖥 phoenix-profile-platform-desktop",
                "📱 phoenix-profile-platform-mobile"
            ]
        );
    }

    #[test]
    fn many_permissions_fold_behind_more_and_administrator_is_red() {
        let permissions = (0..20)
            .map(|bit| Permission {
                bit,
                role: "Mods".into(),
            })
            .collect();
        let facts = Facts {
            owner: true,
            permissions,
            ..Facts::default()
        };
        let mut f = fixture(false);
        let mut state = ProfileState::default();
        let out = draw(&mut f, &facts, &state, Instant::now());
        let texts = out[0].texts();
        assert_eq!(texts[1], "👑 phoenix-profile-owner");
        assert_eq!(texts.len(), 1 + 1 + PERMISSIONS_SHOWN + 1);
        assert_eq!(texts.last().unwrap(), &"phoenix-profile-more count=8");
        let body = &out[0].boxed().unwrap().children[1]
            .boxed()
            .unwrap()
            .children;
        assert_eq!(
            body[1 + ADMINISTRATOR as usize].boxed().unwrap().surface,
            Surface::Pill(Tone::Danger)
        );
        let key = out[0].presses()[0].key;
        assert_eq!(
            f.actions.get(key),
            Some(&ProfileAction::Expand {
                plugin: "permissions_viewer",
                user: 7
            })
        );
        state.toggle("permissions_viewer", 7);
        let out = draw(&mut f, &facts, &state, Instant::now());
        assert_eq!(out[0].texts().len(), 1 + 1 + 20 + 1);
        assert_eq!(out[0].texts().last().unwrap(), &"phoenix-profile-less");
    }

    #[test]
    fn pictures_are_buttons_that_open_their_link() {
        let facts = Facts {
            pictures: vec![(
                crate::ui::profile::Kind::Avatar,
                "https://cdn.discordapp.com/avatars/7/a.png?size=4096".into(),
            )],
            ..Facts::default()
        };
        let mut f = fixture(false);
        let out = draw(&mut f, &facts, &ProfileState::default(), Instant::now());
        let press = out[0].presses()[0].clone();
        assert_eq!(
            f.actions.get(press.key),
            Some(&ProfileAction::OpenUrl(
                "https://cdn.discordapp.com/avatars/7/a.png?size=4096".into()
            ))
        );
        assert_eq!(out[0].texts()[1], "🖼 phoenix-profile-view-avatar");
    }

    #[test]
    fn other_sections_are_rows_with_a_muted_detail() {
        let section = Section {
            plugin: "show_connections",
            title: "Connections".into(),
            rows: vec![Row {
                text: "ken".into(),
                detail: Some("GitHub".into()),
                action: None,
            }],
        };
        let out = rows(&section);
        assert_eq!(out[0].texts(), ["ken", "GitHub"]);
    }

    #[test]
    fn sections_enter_one_after_another() {
        let facts = Facts {
            platforms: vec![(Platform::Web, Status::Idle)],
            pictures: vec![(crate::ui::profile::Kind::Avatar, "https://x/a.png".into())],
            ..Facts::default()
        };
        let mut f = fixture(true);
        let t0 = Instant::now();
        let out = draw(&mut f, &facts, &ProfileState::default(), t0 + STAGGER / 2);
        let first = out[0].boxed().unwrap().motion.opacity;
        let second = out[1].boxed().unwrap().motion.opacity;
        assert!(first >= second, "{first} {second}");
        assert!(f.motions.moving(t0));
        let later = draw(
            &mut f,
            &facts,
            &ProfileState::default(),
            t0 + ENTER.duration * 3,
        );
        assert!(later.iter().all(|n| n.boxed().unwrap().motion.is_settled()));
    }

    #[test]
    fn both_languages_have_every_key() {
        for lang in ["en", "ru"] {
            let tr = phoecord_i18n::Localizer::new(lang);
            for key in KEYS {
                assert!(tr.try_t(key).is_some(), "{lang}: {key}");
            }
        }
    }
}
