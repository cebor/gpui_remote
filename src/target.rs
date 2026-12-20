//! The widget inventory: what the interface reports to a widget operation,
//! the target grammar that addresses it (`#ID`, `~SUBSTRING`, `=TEXT`, exact text),
//! and the text form of nodes and match errors.

use std::collections::HashMap;
use std::fmt;

use gpui::accesskit::{self, Action, NodeId, Role, TreeUpdate};

use crate::geometry::{Point, Rect, Size};

/// What a command addresses.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Target {
    /// `#ID`: a widget id given with `.id("...")`.
    Id(String),
    /// `~SUBSTRING`: text that contains the substring.
    Contains(String),
    /// `=TEXT` or anything else: text that is exactly this. `=` lets the text
    /// start with `#`, `~` or `=`.
    Text(String),
}

impl Target {
    pub(crate) fn parse(text: &str) -> Self {
        if let Some(id) = text.strip_prefix('#').filter(|id| !id.is_empty()) {
            Self::Id(id.to_owned())
        } else if let Some(sub) = text.strip_prefix('~').filter(|sub| !sub.is_empty()) {
            Self::Contains(sub.to_owned())
        } else if let Some(exact) = text.strip_prefix('=').filter(|exact| !exact.is_empty()) {
            Self::Text(exact.to_owned())
        } else {
            Self::Text(text.to_owned())
        }
    }

    pub(crate) fn matches(&self, node: &Node) -> bool {
        match self {
            Self::Id(id) => node.id.as_deref() == Some(id.as_str()),
            Self::Contains(sub) => node
                .text
                .as_deref()
                .is_some_and(|t| t.contains(sub.as_str())),
            Self::Text(text) => node.text.as_deref() == Some(text.as_str()),
        }
    }

    /// The text a "similar" hint compares against, if the target is text.
    fn needle(&self) -> Option<&str> {
        match self {
            Self::Id(_) => None,
            Self::Contains(text) | Self::Text(text) => Some(text),
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => write!(f, "#{id}"),
            Self::Contains(sub) => write!(f, "~{sub}"),
            Self::Text(text) if text.starts_with(['#', '~', '=']) => write!(f, "={text}"),
            Self::Text(text) => f.write_str(text),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Text,
    Input,
    Focusable,
    Scrollable,
    Container,
    Custom,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Input => "input",
            Self::Focusable => "focusable",
            Self::Scrollable => "scrollable",
            Self::Container => "container",
            Self::Custom => "custom",
        }
    }

    /// The outline colour `screenshot --annotate` draws this kind in.
    pub(crate) fn color(self) -> [u8; 4] {
        match self {
            Self::Text => [0, 200, 255, 255],
            Self::Input | Self::Focusable => [255, 200, 0, 255],
            Self::Container => [255, 0, 200, 255],
            Self::Scrollable => [0, 220, 120, 255],
            Self::Custom => [255, 120, 0, 255],
        }
    }
}

/// One element as the accessibility tree reports it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Node {
    pub(crate) kind: Kind,
    /// The id given with `.accessibility_id("...")`.
    pub(crate) id: Option<String>,
    /// Layout bounds in logical pixels, after any scroll translation.
    pub(crate) bounds: Rect,
    /// The on-screen part, `None` when scrolled or clipped away.
    pub(crate) visible: Option<Rect>,
    pub(crate) text: Option<String>,
    pub(crate) focused: bool,
    /// Scroll offset and content size of a scroll view.
    pub(crate) scroll: Option<(Point, Size)>,
}

impl Node {
    /// Visible bounds when there are any, layout bounds otherwise.
    pub(crate) fn rect(&self) -> Rect {
        self.visible.unwrap_or(self.bounds)
    }
}

const INPUT_ROLES: &[Role] = &[
    Role::TextInput,
    Role::MultilineTextInput,
    Role::SearchInput,
    Role::PasswordInput,
    Role::EmailInput,
    Role::NumberInput,
    Role::PhoneNumberInput,
    Role::UrlInput,
    Role::DateInput,
    Role::DateTimeInput,
    Role::WeekInput,
    Role::MonthInput,
    Role::TimeInput,
];

fn kind(node: &accesskit::Node) -> Kind {
    let role = node.role();
    if INPUT_ROLES.contains(&role) {
        Kind::Input
    } else if matches!(role, Role::Label | Role::Heading | Role::Paragraph) {
        Kind::Text
    } else if role == Role::ScrollView {
        Kind::Scrollable
    } else if node.supports_action(Action::Click) || node.supports_action(Action::Focus) {
        Kind::Focusable
    } else if !node.children().is_empty() {
        Kind::Container
    } else {
        Kind::Custom
    }
}

/// Every node of an accessibility tree snapshot below the root, depth first
/// in child order, in the logical pixels of a window `scale` times smaller
/// than the tree's physical bounds and `viewport` large.
pub(crate) fn collect(update: &TreeUpdate, scale: f32, viewport: Size) -> Vec<Node> {
    let index: HashMap<NodeId, &accesskit::Node> =
        update.nodes.iter().map(|(id, node)| (*id, node)).collect();
    let root = update.tree.as_ref().map_or(NodeId(0), |tree| tree.root);
    let screen = Rect::new(Point::ORIGIN, viewport);
    let logical = |node: &accesskit::Node| {
        node.bounds().map_or(Rect::default(), |b| Rect {
            x: b.x0 as f32 / scale,
            y: b.y0 as f32 / scale,
            width: (b.x1 - b.x0) as f32 / scale,
            height: (b.y1 - b.y0) as f32 / scale,
        })
    };
    let mut out = Vec::new();
    // (node, the visible area its ancestors leave it)
    let mut stack: Vec<(NodeId, Option<Rect>)> = Vec::new();
    if let Some(node) = index.get(&root) {
        stack.extend(node.children().iter().rev().map(|id| (*id, Some(screen))));
    }
    while let Some((id, clip)) = stack.pop() {
        let Some(node) = index.get(&id) else {
            continue;
        };
        if node.role() == Role::TextRun {
            continue;
        }
        let kind = kind(node);
        let bounds = logical(node);
        let visible = clip.and_then(|clip| bounds.intersection(&clip));
        let text = match kind {
            Kind::Text | Kind::Input => node.value().or(node.label()),
            _ => node.label().or(node.value()),
        };
        let scroll = (kind == Kind::Scrollable)
            .then(|| {
                node.children()
                    .iter()
                    .filter_map(|child| index.get(child))
                    .map(|child| logical(child))
                    .reduce(|a, b| a.union(&b))
            })
            .flatten()
            .map(|content| {
                (
                    Point::new(bounds.x - content.x, bounds.y - content.y),
                    Size::new(content.width, content.height),
                )
            });
        let inner = if kind == Kind::Scrollable {
            visible
        } else {
            clip
        };
        stack.extend(node.children().iter().rev().map(|child| (*child, inner)));
        out.push(Node {
            kind,
            id: node.author_id().map(str::to_owned),
            bounds,
            visible,
            text: text.map(str::to_owned),
            focused: update.focus == id,
            scroll,
        });
    }
    out
}

/// The nodes `tree` and `--annotate` show: anonymous containers only when
/// nothing else lies inside them, so layout rows and columns drop out while
/// an icon-only button stays addressable.
pub(crate) fn filtered(nodes: &[Node], all: bool) -> Vec<&Node> {
    if all {
        return nodes.iter().collect();
    }
    nodes
        .iter()
        .enumerate()
        .filter(|(i, node)| {
            node.kind != Kind::Container
                || node.id.is_some()
                || !nodes
                    .iter()
                    .enumerate()
                    .any(|(j, other)| j != *i && inside(other.bounds, node.bounds))
        })
        .map(|(_, node)| node)
        .collect()
}

fn inside(inner: Rect, outer: Rect) -> bool {
    inner.x >= outer.x
        && inner.y >= outer.y
        && inner.x + inner.width <= outer.x + outer.width
        && inner.y + inner.height <= outer.y + outer.height
}

/// `X Y W H`, rounded to logical pixels.
pub(crate) fn rect_words(r: Rect) -> String {
    format!(
        "{} {} {} {}",
        r.x.round(),
        r.y.round(),
        r.width.round(),
        r.height.round()
    )
}

/// The point `tap` clicks: the centre of the visible bounds, rounded.
pub(crate) fn centre(r: Rect) -> (f32, f32) {
    (
        (r.x + r.width / 2.0).round(),
        (r.y + r.height / 2.0).round(),
    )
}

/// `{idx} {kind} at {cx},{cy} box {x} {y} {w} {h}[ id=..][ focused][ hidden][ offset ..][ text=".."]`.
pub(crate) fn node_line(index: usize, node: &Node) -> String {
    let rect = node.rect();
    let (cx, cy) = centre(rect);
    let mut line = format!(
        "{index} {} at {cx},{cy} box {}",
        node.kind.name(),
        rect_words(rect)
    );
    if let Some(id) = &node.id {
        line.push_str(&format!(" id={}", escape(id)));
    }
    if node.focused {
        line.push_str(" focused");
    }
    if node.visible.is_none() {
        line.push_str(" hidden");
    }
    if let Some((offset, content)) = node.scroll {
        line.push_str(&format!(
            " offset {},{} content {}x{}",
            offset.x.round(),
            offset.y.round(),
            content.width.round(),
            content.height.round()
        ));
    }
    if let Some(text) = &node.text {
        line.push_str(&format!(" text=\"{}\"", escape(text)));
    }
    line
}

/// Appends one character made safe for one protocol line.
fn escape_char(out: &mut String, c: char) {
    match c {
        '\\' => out.push_str("\\\\"),
        '"' => out.push_str("\\\""),
        c if c.is_control()
            || ('\u{E000}'..='\u{F8FF}').contains(&c)
            || ('\u{F0000}'..='\u{10FFFF}').contains(&c) =>
        {
            out.push_str(&format!("\\u{{{:04X}}}", u32::from(c)));
        }
        c => out.push(c),
    }
}

/// Text made safe for one protocol line: `\` and `"` escaped, control and
/// Private Use Area characters (icon fonts) as `\u{XXXX}`.
pub(crate) fn escape_full(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        escape_char(&mut out, c);
    }
    out
}

/// [`escape_full`], cut after 80 characters.
pub(crate) fn escape(text: &str) -> String {
    const LIMIT: usize = 80;
    let mut out = String::new();
    for (i, c) in text.chars().enumerate() {
        if i == LIMIT {
            out.push_str("...");
            break;
        }
        escape_char(&mut out, c);
    }
    out
}

/// Resolves a target to one node for `find` and `tap`, or the error reply
/// without its `err ` prefix. Without `nth`, only visible matches count:
/// a match scrolled out of view does not make a visible one ambiguous.
pub(crate) fn pick<'a>(
    nodes: &'a [Node],
    target: &Target,
    nth: Option<usize>,
) -> Result<&'a Node, String> {
    let matches: Vec<&Node> = nodes.iter().filter(|n| target.matches(n)).collect();
    if matches.is_empty() {
        return Err(not_found(nodes, target));
    }
    let chosen = match nth {
        Some(n) => *matches
            .get(n.wrapping_sub(1))
            .ok_or_else(|| format!("only {} matches for {target}", matches.len()))?,
        None => {
            let visible: Vec<&Node> = matches
                .iter()
                .copied()
                .filter(|n| n.visible.is_some())
                .collect();
            match visible.as_slice() {
                [] => matches[0],
                [only] => only,
                many => {
                    let listed: Vec<String> =
                        many.iter().take(5).map(|m| rect_words(m.rect())).collect();
                    return Err(format!(
                        "ambiguous: {} matches (use --nth): {}",
                        many.len(),
                        listed.join("; ")
                    ));
                }
            }
        }
    };
    if chosen.visible.is_none() {
        return Err(format!(
            "not visible: {} (scroll it into view)",
            rect_words(chosen.bounds)
        ));
    }
    Ok(chosen)
}

/// `not found: TARGET` with up to three texts that contain the target's
/// text or are contained in it, ignoring case.
pub(crate) fn not_found(nodes: &[Node], target: &Target) -> String {
    let mut message = format!("not found: {target}");
    let Some(needle) = target.needle().map(str::to_lowercase) else {
        return message;
    };
    let mut similar: Vec<&str> = Vec::new();
    for text in nodes.iter().filter_map(|n| n.text.as_deref()) {
        let lower = text.to_lowercase();
        if text.is_empty() || similar.contains(&text) {
            continue;
        }
        if lower.contains(&needle) || needle.contains(&lower) {
            similar.push(text);
            if similar.len() == 3 {
                break;
            }
        }
    }
    if !similar.is_empty() {
        let quoted: Vec<String> = similar
            .iter()
            .map(|t| format!("\"{}\"", escape(t)))
            .collect();
        message.push_str(&format!("; similar: {}", quoted.join(", ")));
    }
    message
}

/// A visible, unfocused node with layout bounds `rect` (x, y, w, h).
#[cfg(test)]
pub(crate) fn test_node(
    kind: Kind,
    id: Option<&'static str>,
    rect: (f32, f32, f32, f32),
    text: Option<&str>,
) -> Node {
    let bounds = Rect::new(Point::new(rect.0, rect.1), Size::new(rect.2, rect.3));
    Node {
        kind,
        id: id.map(str::to_owned),
        bounds,
        visible: Some(bounds),
        text: text.map(str::to_owned),
        focused: false,
        scroll: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_grammar() {
        assert_eq!(Target::parse("#name"), Target::Id("name".into()));
        assert_eq!(Target::parse("~Sav"), Target::Contains("Sav".into()));
        assert_eq!(Target::parse("Row 60"), Target::Text("Row 60".into()));
        // A bare sigil is text, not an empty id.
        assert_eq!(Target::parse("#"), Target::Text("#".into()));
        assert_eq!(Target::parse("~"), Target::Text("~".into()));
        // `=` quotes text that starts with a sigil.
        assert_eq!(Target::parse("=Save"), Target::Text("Save".into()));
        assert_eq!(Target::parse("=#x"), Target::Text("#x".into()));
        assert_eq!(Target::parse("=~x"), Target::Text("~x".into()));
        assert_eq!(Target::parse("=="), Target::Text("=".into()));
        assert_eq!(Target::parse("="), Target::Text("=".into()));
    }

    #[test]
    fn target_display_round_trips() {
        for text in ["Save", "#x", "~x", "=", "==", "=#x", "a=b"] {
            let target = Target::Text(text.into());
            assert_eq!(Target::parse(&target.to_string()), target, "{text}");
        }
        for target in [Target::Id("a".into()), Target::Contains("b".into())] {
            assert_eq!(Target::parse(&target.to_string()), target);
        }
        assert_eq!(Target::Text("#x".into()).to_string(), "=#x");
        assert_eq!(Target::Text("Save".into()).to_string(), "Save");
    }

    #[test]
    fn id_target_matches_custom_ids_only() {
        let n = test_node(
            Kind::Container,
            Some("settings"),
            (0.0, 0.0, 10.0, 10.0),
            None,
        );
        assert!(Target::parse("#settings").matches(&n));
        assert!(!Target::parse("#other").matches(&n));
        assert!(!Target::parse("settings").matches(&n));
    }

    #[test]
    fn pick_reports_ambiguity_nth_and_visibility() {
        let mut nodes = vec![
            test_node(Kind::Text, None, (0.0, 0.0, 40.0, 20.0), Some("Save")),
            test_node(Kind::Text, None, (0.0, 30.0, 40.0, 20.0), Some("Save")),
            test_node(Kind::Text, None, (0.0, 900.0, 40.0, 20.0), Some("Row 60")),
        ];
        nodes[2].visible = None;
        let save = Target::parse("Save");
        assert_eq!(
            pick(&nodes, &save, None).unwrap_err(),
            "ambiguous: 2 matches (use --nth): 0 0 40 20; 0 30 40 20"
        );
        assert_eq!(pick(&nodes, &save, Some(2)).unwrap().bounds.y, 30.0);
        assert_eq!(
            pick(&nodes, &save, Some(3)).unwrap_err(),
            "only 2 matches for Save"
        );
        assert_eq!(
            pick(&nodes, &Target::parse("Row 60"), None).unwrap_err(),
            "not visible: 0 900 40 20 (scroll it into view)"
        );
        assert_eq!(
            pick(&nodes, &Target::parse("sav"), None).unwrap_err(),
            "not found: sav; similar: \"Save\""
        );
    }

    #[test]
    fn not_found_names_text_targets_unambiguously() {
        let nodes = vec![test_node(
            Kind::Text,
            None,
            (0.0, 0.0, 40.0, 20.0),
            Some("x"),
        )];
        assert!(not_found(&nodes, &Target::Text("#x".into())).starts_with("not found: =#x"),);
    }

    #[test]
    fn pick_ignores_hidden_matches_without_nth() {
        let mut nodes = vec![
            test_node(Kind::Text, None, (0.0, 900.0, 40.0, 20.0), Some("Item")),
            test_node(Kind::Text, None, (0.0, 30.0, 40.0, 20.0), Some("Item")),
            test_node(Kind::Text, None, (0.0, 120.0, 40.0, 20.0), Some("Gone")),
            test_node(Kind::Text, None, (0.0, 150.0, 40.0, 20.0), Some("Gone")),
        ];
        nodes[0].visible = None;
        nodes[2].visible = None;
        nodes[3].visible = None;
        let item = Target::parse("Item");
        assert_eq!(pick(&nodes, &item, None).unwrap().bounds.y, 30.0);
        assert_eq!(
            pick(&nodes, &Target::parse("Gone"), None).unwrap_err(),
            "not visible: 0 120 40 20 (scroll it into view)"
        );
        assert_eq!(
            pick(&nodes, &item, Some(1)).unwrap_err(),
            "not visible: 0 900 40 20 (scroll it into view)"
        );
    }

    #[test]
    fn collect_scales_clips_and_classifies() {
        use accesskit::{Rect as Bounds, Tree, TreeId};
        let at = |role, (x0, y0, x1, y1): (f64, f64, f64, f64)| {
            let mut node = accesskit::Node::new(role);
            node.set_bounds(Bounds { x0, y0, x1, y1 });
            node
        };
        let mut root = accesskit::Node::new(Role::Window);
        root.set_children(vec![NodeId(1), NodeId(2), NodeId(5)]);
        let mut button = at(Role::Button, (0.0, 0.0, 40.0, 20.0));
        button.add_action(Action::Click);
        button.set_author_id("save".to_owned());
        button.set_children(vec![NodeId(6)]);
        let mut list = at(Role::ScrollView, (0.0, 100.0, 200.0, 200.0));
        list.set_children(vec![NodeId(3), NodeId(4)]);
        let mut row = at(Role::Label, (0.0, 80.0, 200.0, 120.0));
        row.set_value("Row 1".to_owned());
        let mut hidden = at(Role::Label, (0.0, 300.0, 200.0, 340.0));
        hidden.set_value("Row 9".to_owned());
        let mut input = at(Role::TextInput, (0.0, 400.0, 100.0, 420.0));
        input.set_value("Ada".to_owned());
        let run = at(Role::TextRun, (0.0, 0.0, 1.0, 1.0));
        let update = TreeUpdate {
            nodes: vec![
                (NodeId(0), root),
                (NodeId(1), button),
                (NodeId(2), list),
                (NodeId(3), row),
                (NodeId(4), hidden),
                (NodeId(5), input),
                (NodeId(6), run),
            ],
            tree: Some(Tree::new(NodeId(0))),
            tree_id: TreeId::ROOT,
            focus: NodeId(5),
        };
        let nodes = collect(&update, 2.0, Size::new(100.0, 200.0));
        let kinds: Vec<Kind> = nodes.iter().map(|n| n.kind).collect();
        assert_eq!(
            kinds,
            [
                Kind::Focusable,
                Kind::Scrollable,
                Kind::Text,
                Kind::Text,
                Kind::Input
            ]
        );
        assert_eq!(nodes[0].id.as_deref(), Some("save"));
        assert_eq!(
            nodes[0].bounds,
            Rect::new(Point::ORIGIN, Size::new(20.0, 10.0))
        );
        // The list clips its rows: the first is cut to the list's top, the
        // second scrolled out of it.
        assert_eq!(
            nodes[2].visible,
            Some(Rect::new(Point::new(0.0, 50.0), Size::new(100.0, 10.0)))
        );
        assert_eq!(nodes[3].visible, None);
        assert_eq!(
            nodes[1].scroll,
            Some((Point::new(0.0, 10.0), Size::new(100.0, 130.0)))
        );
        assert_eq!(nodes[4].text.as_deref(), Some("Ada"));
        assert!(nodes[4].focused && !nodes[0].focused);
        // Off the bottom of the window.
        assert_eq!(nodes[4].visible, None);
    }

    #[test]
    fn filter_drops_anonymous_containers_with_content() {
        let nodes = vec![
            test_node(Kind::Container, None, (0.0, 0.0, 100.0, 100.0), None),
            test_node(Kind::Text, None, (10.0, 10.0, 20.0, 10.0), Some("Save")),
            // An icon-only button: nothing inside, so it stays.
            test_node(Kind::Container, None, (50.0, 50.0, 16.0, 16.0), None),
            test_node(
                Kind::Container,
                Some("settings"),
                (0.0, 0.0, 100.0, 100.0),
                None,
            ),
        ];
        let shown: Vec<_> = filtered(&nodes, false)
            .into_iter()
            .map(|n| (n.kind, n.bounds.x))
            .collect();
        assert_eq!(
            shown,
            [
                (Kind::Text, 10.0),
                (Kind::Container, 50.0),
                (Kind::Container, 0.0)
            ]
        );
        assert_eq!(filtered(&nodes, true).len(), 4);
    }

    #[test]
    fn node_line_format_and_escaping() {
        let mut n = test_node(
            Kind::Input,
            Some("name"),
            (10.0, 20.0, 100.0, 30.0),
            Some("a\"b\\\u{E001}\n"),
        );
        n.focused = true;
        assert_eq!(
            node_line(3, &n),
            "3 input at 60,35 box 10 20 100 30 id=name focused text=\"a\\\"b\\\\\\u{E001}\\u{000A}\""
        );
        let long = "x".repeat(100);
        assert_eq!(escape(&long), format!("{}...", "x".repeat(80)));
    }

    #[test]
    fn escape_full_keeps_the_whole_text() {
        assert_eq!(escape_full(&"x".repeat(100)).len(), 100);
        assert_eq!(escape_full("a\"b\\c\nd"), "a\\\"b\\\\c\\u{000A}d");
    }
}
