use std::collections::HashMap;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::Line,
    widgets::{Paragraph, Widget},
};

use super::*;

pub(super) struct AgentRow {
    pub(super) pane_id: String,
    pub(super) status: crate::api::schema::AgentStatus,
    pub(super) focused: bool,
    pub(super) rows: Vec<Vec<crate::ui::ResolvedToken>>,
    /// Set while the person has marked this agent TODO.
    pub(super) todo: Option<AgentRowTodo>,
    /// What the server read from a Claude agent's transcript.
    pub(super) insight: super::agent_insight_view::AgentInsightView,
    /// The head in the pinned section: its name in the accent colour.
    pub(super) head: bool,
    /// A row of the pinned section: one line whose name keeps its length
    /// while the login after it shortens.
    pub(super) name_first: bool,
}

pub(super) struct AgentRowTodo {
    /// The pending reminder, already formatted in local time.
    pub(super) reminder: Option<String>,
}

/// Reads the TODO mark the server sends as reserved agent tokens.
pub(super) fn agent_todo(agent: &crate::protocol::ClientShellAgent) -> Option<AgentRowTodo> {
    let token = |name: &str| {
        agent
            .tokens
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    token(crate::pane_todo::TODO_TOKEN)?;
    let reminder = token(crate::pane_todo::REMIND_AT_TOKEN)
        .and_then(|value| value.parse::<u64>().ok())
        .map(|at| {
            crate::pane_todo::format_remind_at(
                at,
                crate::pane_todo::unix_now(),
                crate::pane_todo::cached_local_utc_offset_secs(),
            )
        });
    Some(AgentRowTodo { reminder })
}

/// The colour of the TODO mark, apart from every other mark: a pale red, a
/// deeper one on light themes, the terminal's light red without RGB colours.
pub(super) fn todo_mark_color(palette: &Palette) -> ratatui::style::Color {
    use ratatui::style::Color;

    match palette.text {
        Color::Rgb(r, g, b) if luminance(r, g, b) < 128 => Color::Rgb(190, 90, 90),
        Color::Rgb(..) => Color::Rgb(230, 150, 150),
        _ => Color::LightRed,
    }
}

fn luminance(r: u8, g: u8, b: u8) -> u32 {
    (299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b)) / 1000
}

/// Background of a TODO row: the TODO mark's colour mixed into the sidebar
/// background, stronger on the focused row.
pub(super) fn todo_row_bg(palette: &Palette, focused: bool) -> ratatui::style::Color {
    use ratatui::style::Color;

    let base = [palette.sidebar_bg, palette.panel_bg]
        .into_iter()
        .find_map(|color| match color {
            Color::Rgb(r, g, b) => Some((r, g, b)),
            _ => None,
        })
        .unwrap_or((30, 30, 46));
    let Color::Rgb(r, g, b) = todo_mark_color(palette) else {
        return palette.surface1;
    };
    let amount = if focused { 0.40 } else { 0.24 };
    let mix =
        |from: u8, to: u8| (f32::from(from) + (f32::from(to) - f32::from(from)) * amount) as u8;
    Color::Rgb(mix(base.0, r), mix(base.1, g), mix(base.2, b))
}

pub(super) fn ordered_agent_pane_ids(
    snapshot: &ClientShellSnapshot,
    sort: crate::config::AgentPanelSortConfig,
) -> Vec<String> {
    if snapshot.agent_view_label.is_some() {
        return snapshot
            .agent_order
            .iter()
            .filter(|pane_id| {
                snapshot
                    .agents
                    .iter()
                    .any(|agent| agent.pane_id == pane_id.as_str())
            })
            .cloned()
            .collect();
    }
    if super::agent_directions::groups_by_labels(sort) {
        return super::agent_directions::label_group_order(snapshot, sort);
    }
    let mut agents = snapshot.agents.iter().collect::<Vec<_>>();
    if sort == crate::config::AgentPanelSortConfig::Priority {
        agents.sort_by_key(|agent| {
            (
                std::cmp::Reverse(status_priority(agent.agent_status)),
                std::cmp::Reverse(agent.state_change_seq),
            )
        });
    }
    agents
        .into_iter()
        .map(|agent| agent.pane_id.clone())
        .collect()
}

/// One row of the agents list: a folder, an agent at a folder depth, or the
/// head of a priority group.
enum AgentPanelRow {
    Folder(super::folders::FolderRow),
    /// The head of a group in the views by labels.
    Direction(super::agent_directions::DirectionRow),
    Agent(AgentRow, u16),
    Closed(super::folders::ClosedAgentEntry),
    Group {
        head: super::folders::GroupHead,
        count: usize,
        status: crate::api::schema::AgentStatus,
        collapsed: bool,
    },
}

/// The widths of a list's folder counts, so they stand in columns: waiting
/// ("9○"), working ("4●") and the total. A column no folder needs is left
/// out. Each mark is followed by a blank, which a wide-drawn mark may spill
/// into without covering a digit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct FolderCountColumns {
    waiting: u16,
    limited: u16,
    working: u16,
    total: u16,
}

impl FolderCountColumns {
    pub(super) fn of<'a>(folders: impl IntoIterator<Item = &'a super::folders::FolderRow>) -> Self {
        let digits = |count: usize| {
            if count == 0 {
                0
            } else {
                count.to_string().len() as u16
            }
        };
        folders
            .into_iter()
            .fold(Self::default(), |columns, folder| Self {
                waiting: columns.waiting.max(digits(folder.waiting)),
                limited: columns.limited.max(digits(folder.limited)),
                working: columns.working.max(digits(folder.working)),
                total: columns.total.max(digits(folder.count)),
            })
    }

    fn width(self) -> u16 {
        let field = |digits: u16| if digits == 0 { 0 } else { digits + 2 };
        field(self.waiting) + field(self.limited) + field(self.working) + self.total
    }
}

pub(super) fn render_agent_panel(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    agent_scroll: &mut usize,
    view: &super::render::SidebarFolderView<'_>,
    hits: &mut ShellHitMap,
    top_rule: bool,
) {
    // A server-side agent view keeps its own order and stays flat.
    let folders = view.folders.filter(|_| snapshot.agent_view_label.is_none());
    let sort = config.agent_panel_sort;
    let by_labels = folders.is_some() && super::agent_directions::groups_by_labels(sort);
    let view_label = folders.map(|_| agent_view_label(sort));
    if area.height == 0 {
        return;
    }
    let title_y = if top_rule {
        render_agent_panel_rule(buffer, area, config);
        if area.height < 2 {
            return;
        }
        area.y + 1
    } else {
        area.y
    };
    let title = Rect::new(area.x, title_y, area.width, 1);
    render_agent_panel_title(
        buffer,
        title,
        snapshot.agent_view_label.as_deref(),
        view_label,
        config,
        hits,
    );
    if folders.is_some() {
        hits.agents_header = title;
        if view.drop_top_level {
            buffer.set_style(
                hits.agents_header,
                Style::default()
                    .bg(config.palette.surface1)
                    .fg(config.palette.accent),
            );
        }
    }
    let body_y = title_y.saturating_add(2).min(area.bottom());
    if by_labels {
        let label_width = view_label.map_or(0, |label| display_width(label) as u16);
        let summary = Rect {
            width: title.width.saturating_sub(label_width + 1),
            ..title
        };
        render_waiting_summary(buffer, summary, snapshot, config);
    }
    let body = Rect::new(area.x, body_y, area.width, area.bottom() - body_y);

    let rows = match folders {
        Some(folders) => {
            super::folders::agent_panel_rows(snapshot, folders, sort, &view.filter, view.closed)
                .into_iter()
                .filter_map(|row| match row {
                    super::folders::AgentListRow::Folder(folder) => {
                        Some(AgentPanelRow::Folder(folder))
                    }
                    super::folders::AgentListRow::Direction(head) => {
                        Some(AgentPanelRow::Direction(head))
                    }
                    super::folders::AgentListRow::Agent { pane_id, depth } => if by_labels {
                        super::agent_directions::labelled_agent_row(
                            snapshot, &pane_id, config, false,
                        )
                    } else {
                        agent_row(snapshot, &pane_id, config, None)
                    }
                    .map(|row| AgentPanelRow::Agent(row, depth)),
                    super::folders::AgentListRow::Closed(closed) => {
                        Some(AgentPanelRow::Closed(closed))
                    }
                    super::folders::AgentListRow::Group {
                        head,
                        count,
                        status,
                        collapsed,
                    } => Some(AgentPanelRow::Group {
                        head,
                        count,
                        status,
                        collapsed,
                    }),
                })
                .collect::<Vec<_>>()
        }
        None => agent_rows(snapshot, config, None)
            .into_iter()
            .map(|row| AgentPanelRow::Agent(row, 0))
            .collect(),
    };
    // A list too short for them keeps every line for the agents.
    let rows = if area.height < 8 {
        rows.into_iter()
            .filter(|row| {
                !matches!(
                    row,
                    AgentPanelRow::Group {
                        collapsed: false,
                        ..
                    }
                )
            })
            .collect()
    } else {
        rows
    };
    let columns = FolderCountColumns::of(rows.iter().filter_map(|row| match row {
        AgentPanelRow::Folder(folder) => Some(folder),
        _ => None,
    }));
    let direction_columns = DirectionCountColumns::of(rows.iter().filter_map(|row| match row {
        AgentPanelRow::Direction(head) => Some(head),
        _ => None,
    }));
    let empty_message = (snapshot.agent_view_label.is_some() || view.filter.is_active())
        .then_some(" no matching agents");
    render_agent_list_in(
        buffer,
        body,
        &rows,
        empty_message,
        config,
        agent_scroll,
        hits,
        |row| match row {
            AgentPanelRow::Folder(_)
            | AgentPanelRow::Direction(_)
            | AgentPanelRow::Group { .. }
            | AgentPanelRow::Closed(..) => 1,
            AgentPanelRow::Agent(row, _) => row.rows.len(),
        },
        |buffer, rect, row, hits| match row {
            AgentPanelRow::Folder(folder) => {
                render_folder_row(buffer, rect, folder, columns, view, config);
                hits.folders.push(FolderHit {
                    rect,
                    section: super::folders::FolderSection::Agents,
                    path: folder.path.clone(),
                });
            }
            AgentPanelRow::Direction(head) => {
                render_direction_row(buffer, rect, head, direction_columns, config);
                hits.direction_groups.push((rect, head.key.clone()));
            }
            AgentPanelRow::Agent(row, depth) => {
                hits.agents.push((rect, row.pane_id.clone()));
                let dragged = view.dragged_agent == Some(row.pane_id.as_str());
                render_agent_row_at(buffer, rect, row, *depth, dragged, config);
            }
            AgentPanelRow::Closed(closed) => {
                hits.closed_agents.push((rect, closed.key.clone()));
                render_closed_row(buffer, rect, closed, config);
            }
            AgentPanelRow::Group {
                head,
                count,
                status,
                collapsed,
            } => {
                hits.agent_groups.push((rect, *head));
                render_group_row(buffer, rect, *head, *count, *status, *collapsed, config);
            }
        },
    );
}

/// What the agents header calls a view of the list with folders.
fn agent_view_label(sort: crate::config::AgentPanelSortConfig) -> &'static str {
    match sort {
        crate::config::AgentPanelSortConfig::Spaces => "folders",
        crate::config::AgentPanelSortConfig::Priority => "priority",
        crate::config::AgentPanelSortConfig::Directions => "directions",
        crate::config::AgentPanelSortConfig::Layers => "layers",
    }
}

/// After the agents title, within `line`: how many agents wait for the person
/// ("3 wait", coloured by the most urgent) and, where there is room, how many a
/// usage limit holds ("2⏸") and how many work ("4●").
fn render_waiting_summary(
    buffer: &mut Buffer,
    line: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
) {
    use super::agent_directions::Standing;
    use super::folders::AgentGroup;
    use crate::api::schema::AgentStatus;

    let palette = &config.palette;
    let mut needs_you = 0;
    let mut limited = 0;
    let mut working = 0;
    let mut most_urgent: Option<AgentStatus> = None;
    for agent in &snapshot.agents {
        if AgentGroup::of_agent(agent) == AgentGroup::Limit {
            limited += 1;
            continue;
        }
        match Standing::of(agent) {
            Standing::NeedsYou => {
                needs_you += 1;
                let status = if super::agent_insight_view::Attention::of(agent)
                    == super::agent_insight_view::Attention::Question
                {
                    AgentStatus::Blocked
                } else {
                    agent.agent_status
                };
                if most_urgent.is_none_or(|known| {
                    super::folders::attention_rank(status) < super::folders::attention_rank(known)
                }) {
                    most_urgent = Some(status);
                }
            }
            Standing::Working => working += 1,
            Standing::Idle | Standing::Other => {}
        }
    }
    let waiting_color = status_color(most_urgent.unwrap_or(AgentStatus::Done), palette);
    let mut x = line.x + 8;
    for (text, color) in [
        (format!("{needs_you} wait"), waiting_color, needs_you),
        (format!("{limited}{LIMIT_ICON}"), palette.peach, limited),
        (
            format!(
                "{working}{}",
                status_icon(AgentStatus::Working, config.status_indicators)
            ),
            status_color(AgentStatus::Working, palette),
            working,
        ),
    ]
    .into_iter()
    .filter(|(_, _, count)| *count > 0)
    .map(|(text, color, _)| (text, color))
    {
        let width = display_width(&text) as u16;
        if x + width > line.right() {
            return;
        }
        put_text(
            buffer,
            x,
            line.y,
            width,
            &text,
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        );
        x += width + 1;
    }
}

/// The widths of the counts on group heads in the views by labels, so they
/// stand in columns: needing the person, held by a limit, working, idle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DirectionCountColumns([u16; 4]);

impl DirectionCountColumns {
    fn of<'a>(heads: impl IntoIterator<Item = &'a super::agent_directions::DirectionRow>) -> Self {
        let digits = |count: usize| {
            if count == 0 {
                0
            } else {
                count.to_string().len() as u16
            }
        };
        heads
            .into_iter()
            .fold(Self::default(), |Self(widths), head| {
                Self([
                    widths[0].max(digits(head.needs_you)),
                    widths[1].max(digits(head.limited)),
                    widths[2].max(digits(head.working)),
                    widths[3].max(digits(head.idle)),
                ])
            })
    }

    fn width(self) -> u16 {
        self.0
            .iter()
            .map(|digits| if *digits == 0 { 0 } else { digits + 2 })
            .sum()
    }
}

/// A count in a column `digits` wide with its mark and the blank after it;
/// blanks alone for none.
fn count_field(count: usize, digits: u16, icon: &str) -> String {
    if count == 0 {
        " ".repeat(usize::from(digits) + 2)
    } else {
        format!("{count:>width$}{icon} ", width = usize::from(digits))
    }
}

/// The mark and colour of a state's count.
fn status_mark(
    status: crate::api::schema::AgentStatus,
    config: &ClientShellConfig,
) -> (&'static str, ratatui::style::Color) {
    (
        status_icon(status, config.status_indicators),
        status_color(status, &config.palette),
    )
}

/// A group head in the views by labels: ▾/▸, the group's name, and on the
/// right how many agents inside need the person, are held by a limit, work and
/// idle.
fn render_direction_row(
    buffer: &mut Buffer,
    rect: Rect,
    head: &super::agent_directions::DirectionRow,
    columns: DirectionCountColumns,
    config: &ClientShellConfig,
) {
    use crate::api::schema::AgentStatus;

    let palette = &config.palette;
    if rect.is_empty() {
        return;
    }
    let indent = head
        .depth
        .saturating_mul(2)
        .saturating_add(1)
        .min(rect.width.saturating_sub(4));
    let unlabeled = head.label == super::agent_directions::UNLABELED;
    let name_style = Style::default()
        .fg(if unlabeled {
            palette.overlay0
        } else {
            palette.accent
        })
        .add_modifier(Modifier::BOLD);
    let x = rect.x + indent;
    put_text(
        buffer,
        x,
        rect.y,
        2,
        if head.collapsed { "▸ " } else { "▾ " },
        name_style,
    );
    let right_width = columns.width();
    let name_width = rect
        .right()
        .saturating_sub(x + 2)
        .saturating_sub(right_width + 2);
    put_text(buffer, x + 2, rect.y, name_width, &head.label, name_style);
    if right_width + 7 <= rect.width {
        let mut right_x = rect.right().saturating_sub(right_width + 1);
        for ((count, (icon, color)), digits) in [
            (head.needs_you, status_mark(head.needs_status, config)),
            (head.limited, (LIMIT_ICON, palette.peach)),
            (head.working, status_mark(AgentStatus::Working, config)),
            (head.idle, status_mark(AgentStatus::Idle, config)),
        ]
        .into_iter()
        .zip(columns.0)
        {
            if digits == 0 {
                continue;
            }
            let text = count_field(count, digits, icon);
            let width = display_width(&text) as u16;
            put_text(
                buffer,
                right_x,
                rect.y,
                width,
                &text,
                Style::default().fg(color),
            );
            right_x += width;
        }
    }
    if head.collapsed && head.todo {
        put_text(
            buffer,
            rect.x,
            rect.y,
            1,
            "▌",
            Style::default()
                .fg(todo_mark_color(palette))
                .add_modifier(Modifier::BOLD),
        );
    }
}

/// The head of a priority group: "● done 5", coloured by its most urgent
/// state, with a rule to the edge.
fn render_group_row(
    buffer: &mut Buffer,
    rect: Rect,
    head: super::folders::GroupHead,
    count: usize,
    status: crate::api::schema::AgentStatus,
    collapsed: bool,
    config: &ClientShellConfig,
) {
    let palette = &config.palette;
    let (icon, color) = match head.group {
        super::folders::AgentGroup::Question => (QUESTION_ICON, palette.red),
        super::folders::AgentGroup::Limit => (LIMIT_ICON, palette.peach),
        super::folders::AgentGroup::Closed => (CLOSED_ICON, palette.overlay0),
        _ => (
            status_icon(status, config.status_indicators),
            status_color(status, palette),
        ),
    };
    let label = format!(
        " {} {icon} {} {count} ",
        if collapsed { "▸" } else { "▾" },
        head.label()
    );
    let width = display_width(&label).min(rect.width as usize) as u16;
    put_text(
        buffer,
        rect.x,
        rect.y,
        width,
        &label,
        Style::default().fg(color).add_modifier(Modifier::BOLD),
    );
    let rule = rect.width.saturating_sub(width + 1);
    put_text(
        buffer,
        rect.x + width,
        rect.y,
        rule,
        &"─".repeat(rule as usize),
        Style::default().fg(palette.surface_dim),
    );
}

/// A folder row: ▾/▸, the folder's name, and on the right how many spaces or
/// agents it holds; a collapsed folder also shows the most urgent state inside
/// and a TODO mark when an agent inside has one.
pub(super) fn render_folder_row(
    buffer: &mut Buffer,
    rect: Rect,
    folder: &super::folders::FolderRow,
    columns: FolderCountColumns,
    view: &super::render::SidebarFolderView<'_>,
    config: &ClientShellConfig,
) {
    let palette = &config.palette;
    if rect.is_empty() {
        return;
    }
    let drop_target = view.drop_folder == Some(folder.path.as_str());
    let dragged = view.dragged_folder == Some(folder.path.as_str());
    if drop_target {
        buffer.set_style(rect, Style::default().bg(palette.surface1));
    } else if dragged {
        buffer.set_style(rect, Style::default().bg(palette.surface0));
    }
    let indent = folder
        .depth
        .saturating_mul(2)
        .saturating_add(1)
        .min(rect.width.saturating_sub(4));
    // What waits and what works inside, in columns shared by the list, so a
    // folder shows it even collapsed.
    let field = |count: usize, digits: u16, (icon, color): (&str, ratatui::style::Color)| {
        (count_field(count, digits, icon), Style::default().fg(color))
    };
    let mut right = Vec::<(String, Style)>::new();
    if columns.waiting > 0 {
        right.push(field(
            folder.waiting,
            columns.waiting,
            status_mark(folder.waiting_status, config),
        ));
    }
    if columns.limited > 0 {
        right.push(field(
            folder.limited,
            columns.limited,
            (LIMIT_ICON, palette.peach),
        ));
    }
    if columns.working > 0 {
        right.push(field(
            folder.working,
            columns.working,
            status_mark(crate::api::schema::AgentStatus::Working, config),
        ));
    }
    if columns.total > 0 {
        right.push((
            if folder.count == 0 {
                " ".repeat(usize::from(columns.total))
            } else {
                format!(
                    "{:>width$}",
                    folder.count,
                    width = usize::from(columns.total)
                )
            },
            Style::default().fg(palette.overlay0),
        ));
    }
    // The counts and the blank that keeps them off the edge.
    let right_width = columns.width();
    let mut name_style = Style::default()
        .fg(if drop_target {
            palette.text
        } else if folder.muted {
            palette.overlay0
        } else {
            palette.accent
        })
        .add_modifier(Modifier::BOLD);
    if folder.muted {
        name_style = name_style.add_modifier(Modifier::ITALIC);
    }
    let x = rect.x + indent;
    put_text(
        buffer,
        x,
        rect.y,
        2,
        if folder.collapsed { "▸ " } else { "▾ " },
        name_style,
    );
    let name_width = rect
        .right()
        .saturating_sub(x + 2)
        .saturating_sub(right_width + 2);
    put_text(
        buffer,
        x + 2,
        rect.y,
        name_width,
        super::folders::folder_name(&folder.path),
        name_style,
    );
    if right_width + 7 <= rect.width {
        let mut right_x = rect.right().saturating_sub(right_width + 1);
        for (text, style) in right {
            let width = display_width(&text) as u16;
            put_text(buffer, right_x, rect.y, width, &text, style);
            right_x += width;
        }
    }
    if folder.collapsed && folder.todo {
        put_text(
            buffer,
            rect.x,
            rect.y,
            1,
            "▌",
            Style::default()
                .fg(todo_mark_color(palette))
                .add_modifier(Modifier::BOLD),
        );
    }
}

pub(super) fn render_agent_panel_header(
    buffer: &mut Buffer,
    area: Rect,
    agent_view_label: Option<&str>,
    folder_view_label: Option<&str>,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) -> bool {
    if area.height == 0 {
        return false;
    }
    render_agent_panel_rule(buffer, area, config);
    if area.height < 2 {
        return false;
    }
    render_agent_panel_title(
        buffer,
        Rect::new(area.x, area.y + 1, area.width, 1),
        agent_view_label,
        folder_view_label,
        config,
        hits,
    );
    true
}

fn render_agent_panel_rule(buffer: &mut Buffer, area: Rect, config: &ClientShellConfig) {
    super::render::render_sidebar_rule(buffer, area.x, area.y, area.width, &config.palette);
}

/// " agents" and, on the right, the view that a click switches.
fn render_agent_panel_title(
    buffer: &mut Buffer,
    line: Rect,
    agent_view_label: Option<&str>,
    folder_view_label: Option<&str>,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) {
    put_text(
        buffer,
        line.x,
        line.y,
        line.width,
        " agents",
        Style::default()
            .fg(config.palette.overlay0)
            .add_modifier(Modifier::BOLD),
    );
    let sort_label =
        agent_view_label
            .or(folder_view_label)
            .unwrap_or(match config.agent_panel_sort {
                crate::config::AgentPanelSortConfig::Spaces => "grouped",
                crate::config::AgentPanelSortConfig::Priority => "priority",
                crate::config::AgentPanelSortConfig::Directions => "directions",
                crate::config::AgentPanelSortConfig::Layers => "layers",
            });
    let sort_width = display_width(sort_label).min(line.width as usize) as u16;
    let sort_rect = Rect::new(
        line.right().saturating_sub(sort_width),
        line.y,
        sort_width,
        1,
    );
    hits.agent_sort_toggle = if config.mouse_capture && agent_view_label.is_none() {
        sort_rect
    } else {
        Rect::default()
    };
    put_text(
        buffer,
        sort_rect.x,
        sort_rect.y,
        sort_rect.width,
        sort_label,
        Style::default()
            .fg(if agent_view_label.is_some() {
                config.palette.accent
            } else {
                config.palette.overlay0
            })
            .add_modifier(Modifier::BOLD),
    );
}

pub(super) fn render_agent_list<T>(
    buffer: &mut Buffer,
    area: Rect,
    rows: &[T],
    empty_message: Option<&str>,
    config: &ClientShellConfig,
    agent_scroll: &mut usize,
    hits: &mut ShellHitMap,
    row_lines: impl Fn(&T) -> usize,
    render_row: impl FnMut(&mut Buffer, Rect, &T, &mut ShellHitMap),
) {
    let body = Rect::new(
        area.x,
        area.y.saturating_add(3),
        area.width,
        area.height.saturating_sub(3),
    );
    render_agent_list_in(
        buffer,
        body,
        rows,
        empty_message,
        config,
        agent_scroll,
        hits,
        row_lines,
        render_row,
    );
}

/// Draws the rows that fit `body` from the scroll position on, with a
/// scrollbar when they do not all fit.
#[allow(clippy::too_many_arguments)] // The list's parts, as `render_agent_list` takes them.
fn render_agent_list_in<T>(
    buffer: &mut Buffer,
    body: Rect,
    rows: &[T],
    empty_message: Option<&str>,
    config: &ClientShellConfig,
    agent_scroll: &mut usize,
    hits: &mut ShellHitMap,
    row_lines: impl Fn(&T) -> usize,
    mut render_row: impl FnMut(&mut Buffer, Rect, &T, &mut ShellHitMap),
) {
    hits.agent_body = body;
    if body.is_empty() || rows.is_empty() {
        *agent_scroll = 0;
        if let Some(message) = empty_message.filter(|_| !body.is_empty()) {
            put_text(
                buffer,
                body.x,
                body.y,
                body.width,
                message,
                Style::default()
                    .fg(config.palette.overlay0)
                    .add_modifier(Modifier::DIM),
            );
        }
        return;
    }

    let row_heights = rows
        .iter()
        .map(|row| row_lines(row).max(1).min(u16::MAX as usize) as u16)
        .collect::<Vec<_>>();
    let gaps = rows
        .iter()
        .enumerate()
        .map(|(index, _)| {
            if index + 1 < rows.len() {
                config.agents.row_gap
            } else {
                0
            }
        })
        .collect::<Vec<_>>();
    let metrics =
        super::scroll::list_scroll_metrics(&row_heights, &gaps, body.height, *agent_scroll);
    hits.agent_max_scroll = metrics.max_offset_from_bottom;
    hits.agent_scroll_metrics = Some(metrics);
    *agent_scroll = metrics
        .max_offset_from_bottom
        .saturating_sub(metrics.offset_from_bottom);
    let show_scrollbar = metrics.max_offset_from_bottom > 0 && body.width > 1;
    let content_width = body.width.saturating_sub(u16::from(show_scrollbar));
    let mut y = body.y;
    for (index, row) in rows.iter().enumerate().skip(*agent_scroll) {
        let height = row_heights[index].min(body.height);
        if y.saturating_add(height) > body.bottom() {
            break;
        }
        let rect = Rect::new(body.x, y, content_width, height);
        render_row(buffer, rect, row, hits);
        y = y
            .saturating_add(height)
            .saturating_add(if index + 1 < rows.len() {
                config.agents.row_gap
            } else {
                0
            });
    }

    if show_scrollbar {
        let track = Rect::new(body.right().saturating_sub(1), body.y, 1, body.height);
        hits.agent_scrollbar = track;
        super::scroll::render_list_scrollbar(buffer, track, metrics, &config.palette);
    }
}

pub(super) fn agent_rows(
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    machine: Option<&str>,
) -> Vec<AgentRow> {
    ordered_agent_pane_ids(snapshot, config.agent_panel_sort)
        .into_iter()
        .filter_map(|pane_id| agent_row(snapshot, &pane_id, config, machine))
        .collect()
}

pub(super) fn agent_row(
    snapshot: &ClientShellSnapshot,
    pane_id: &str,
    config: &ClientShellConfig,
    machine: Option<&str>,
) -> Option<AgentRow> {
    let agent = snapshot
        .agents
        .iter()
        .find(|agent| agent.pane_id == pane_id)?;
    let workspace = snapshot
        .workspaces
        .iter()
        .find(|workspace| workspace.workspace_id == agent.workspace_id)?;
    let tab = snapshot.tabs.iter().find(|tab| tab.tab_id == agent.tab_id);
    let pane = snapshot
        .panes
        .iter()
        .find(|pane| pane.pane_id == agent.pane_id);
    let tab_count = snapshot
        .tabs
        .iter()
        .filter(|candidate| candidate.workspace_id == agent.workspace_id)
        .count();
    let tab_label = tab
        .filter(|tab| tab_count > 1 || tab.custom_label)
        .map(|tab| tab.label.as_str());
    let tokens = agent.tokens.iter().cloned().collect::<HashMap<_, _>>();
    let agent_label = agent
        .display_agent
        .as_deref()
        .or(agent.name.as_deref())
        .or(agent.agent.as_deref())
        .or(agent.title.as_deref());
    // A Claude agent names the login it runs under ("claude-cc"): plain
    // "claude" would be the same on every row. A name given by hand stays.
    let agent_label = match (agent_label, tokens.get(crate::agent_insight::LOGIN_TOKEN)) {
        (Some("claude"), Some(login)) => Some(login.as_str()),
        (label, _) => label,
    };
    let labels = agent
        .state_labels
        .iter()
        .cloned()
        .collect::<HashMap<_, _>>();
    let state_text = labels
        .get(status_text(agent.agent_status))
        .map(String::as_str)
        .unwrap_or_else(|| sidebar_status_text(agent.agent_status));
    let canonical_agent = agent
        .agent
        .as_deref()
        .and_then(crate::detect::parse_agent_label);
    let rows = crate::ui::sidebar_agent_rows(
        &config.agents,
        crate::ui::AgentTokenContext {
            machine,
            workspace: &workspace.label,
            tab: tab_label,
            pane: agent
                .title
                .as_deref()
                .or_else(|| pane.and_then(|pane| pane.label.as_deref())),
            agent_label,
            terminal_title: agent.terminal_title.as_deref(),
            terminal_title_stripped: agent.terminal_title_stripped.as_deref(),
            canonical_agent,
            tokens: &tokens,
        },
        state_text,
    );
    Some(AgentRow {
        pane_id: agent.pane_id.clone(),
        status: agent.agent_status,
        focused: agent.focused,
        rows,
        todo: agent_todo(agent),
        insight: super::agent_insight_view::AgentInsightView::of(agent),
        head: false,
        name_first: false,
    })
}

pub(super) fn render_agent_row(
    buffer: &mut Buffer,
    rect: Rect,
    row: &AgentRow,
    config: &ClientShellConfig,
) {
    render_agent_row_at(buffer, rect, row, 0, false, config);
}

/// An agent row indented to its folder depth.
pub(super) fn render_agent_row_at(
    buffer: &mut Buffer,
    rect: Rect,
    row: &AgentRow,
    depth: u16,
    dragged: bool,
    config: &ClientShellConfig,
) {
    let palette = &config.palette;
    let depth_indent = (depth as usize * 2).min((rect.width as usize).saturating_sub(8));
    let row_style = if dragged {
        Style::default().bg(palette.surface1)
    } else if row.todo.is_some() {
        Style::default().bg(todo_row_bg(palette, row.focused))
    } else if row.focused {
        Style::default().bg(palette.active_row_bg)
    } else {
        Style::default()
    };
    let name_style = if row.head {
        Style::default()
            .fg(palette.accent)
            .add_modifier(Modifier::BOLD)
    } else if row.focused {
        Style::default()
            .fg(palette.text)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
            .fg(palette.subtext0)
            .add_modifier(Modifier::BOLD)
    };
    let status_style = Style::default().fg(status_color(row.status, palette));
    let secondary = Style::default().fg(palette.overlay0);
    let icon = if row.insight.question_in_front()
        && row.status != crate::api::schema::AgentStatus::Blocked
    {
        (QUESTION_ICON, Style::default().fg(palette.red))
    } else {
        (
            status_icon(row.status, config.status_indicators),
            Style::default().fg(status_color(row.status, palette)),
        )
    };
    let rows = if row.rows.is_empty() {
        vec![vec![crate::ui::ResolvedToken {
            kind: crate::ui::ResolvedTokenKind::StateIcon,
            style: Default::default(),
        }]]
    } else {
        row.rows.clone()
    };
    let line_count = rows.len().min(rect.height as usize);
    let row_badge = row_badge(row, palette);
    for (index, tokens) in rows.iter().take(line_count).enumerate() {
        let indent = depth_indent + if index == 0 { 1 } else { 3 };
        // The badge sits at the right end of the last line.
        let badge = row_badge
            .as_ref()
            .filter(|_| index + 1 == line_count)
            .filter(|(badge, _)| display_width(badge) + indent + 4 <= rect.width as usize);
        let badge_width = badge.map_or(0, |(badge, _)| display_width(badge)) as u16;
        let badge_gap = if badge.is_some() { BADGE_GAP } else { 0 };
        let text_width =
            rect.width
                .saturating_sub(indent as u16 + badge_width + badge_gap) as usize;
        let fitted;
        let tokens = if row.name_first {
            fitted = fit_name_first(tokens, display_width(icon.0), text_width);
            &fitted
        } else {
            tokens
        };
        let mut spans = vec![ratatui::text::Span::raw(" ".repeat(indent))];
        spans.extend(crate::ui::resolved_token_spans(
            tokens,
            icon,
            status_style,
            name_style,
            secondary,
            secondary,
            palette,
            text_width,
        ));
        let y = rect.y + index as u16;
        Paragraph::new(Line::from(spans))
            .style(row_style)
            .render(Rect::new(rect.x, y, rect.width, 1), buffer);
        if row.todo.is_some() {
            let mark = row_style
                .fg(todo_mark_color(palette))
                .add_modifier(Modifier::BOLD);
            put_text(buffer, rect.x, y, 1, "▌", mark);
        }
        if let Some((badge, color)) = badge {
            put_text(
                buffer,
                rect.right().saturating_sub(badge_width),
                y,
                badge_width,
                badge,
                row_style.fg(*color).add_modifier(Modifier::BOLD),
            );
        }
    }
}

/// Blank cells between an agent row's text and the badge at its right end.
const BADGE_GAP: u16 = 1;
/// A login shortened below this says nothing: it goes instead.
const SHORTEST_LOGIN: usize = 4;
/// The cells of " · " between a name and its login.
const NAME_LOGIN_SEPARATOR: usize = 3;

/// A pinned section row's state icon, name and login fitted into `width`
/// cells: the login shortens and then goes before the name shortens.
fn fit_name_first(
    tokens: &[crate::ui::ResolvedToken],
    icon_width: usize,
    width: usize,
) -> Vec<crate::ui::ResolvedToken> {
    use crate::ui::ResolvedTokenKind::{Custom, Workspace};

    let name_width = tokens
        .iter()
        .find_map(|token| match &token.kind {
            Workspace(name) => Some(display_width(name)),
            _ => None,
        })
        .unwrap_or(0);
    let room = width.saturating_sub(icon_width + 1);
    let login_room = room.saturating_sub(name_width + NAME_LOGIN_SEPARATOR);
    tokens
        .iter()
        .filter_map(|token| {
            let kind = match &token.kind {
                Workspace(name) => Workspace(crate::ui::truncate_end(name, room)),
                Custom(login) if login_room >= SHORTEST_LOGIN.min(display_width(login)) => {
                    Custom(crate::ui::truncate_end(login, login_room))
                }
                Custom(_) => return None,
                kind => kind.clone(),
            };
            Some(crate::ui::ResolvedToken {
                kind,
                style: token.style,
            })
        })
        .collect()
}

/// What marks an agent that asks the person something.
pub(super) const QUESTION_ICON: &str = "?";
/// What marks an agent a usage limit holds.
pub(super) const LIMIT_ICON: &str = "⏸";
/// What marks an agent whose tab was closed.
pub(super) const CLOSED_ICON: &str = "×";

/// A closed agent: its title and how long ago it closed, dimmed. A click
/// opens it again.
fn render_closed_row(
    buffer: &mut Buffer,
    rect: Rect,
    closed: &super::folders::ClosedAgentEntry,
    config: &ClientShellConfig,
) {
    let palette = &config.palette;
    let style = Style::default().fg(palette.overlay0);
    let age = age_label(crate::pane_todo::unix_now().saturating_sub(closed.closed_at));
    let age_width = display_width(&age) as u16 + 1;
    put_text(buffer, rect.x + 1, rect.y, 2, CLOSED_ICON, style);
    let title_width = rect.width.saturating_sub(3 + age_width + 1);
    put_text(
        buffer,
        rect.x + 3,
        rect.y,
        title_width,
        &closed.title,
        style,
    );
    if rect.width > age_width + 12 {
        put_text(
            buffer,
            rect.right().saturating_sub(age_width),
            rect.y,
            age_width,
            &age,
            style.add_modifier(Modifier::DIM),
        );
    }
}

/// "5m", "3h", "2d".
pub(super) fn age_label(seconds: u64) -> String {
    match seconds {
        0..3600 => format!("{}m", (seconds / 60).max(1)),
        3600..86_400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86_400),
    }
}

/// The one badge at the right end of an agent row, the most pressing first:
/// when a limit lifts ("⏸ 18:30", "⏸" alone when unknown), a TODO reminder ("◷ Thu 09:00"), a large
/// context ("212k"; a Codex agent's always).
fn row_badge(row: &AgentRow, palette: &Palette) -> Option<(String, ratatui::style::Color)> {
    use super::agent_insight_view as view;

    if let Some(hit) = row.insight.limit {
        let badge = match view::limit_label(hit) {
            Some(lifts) => format!("{LIMIT_ICON} {lifts} "),
            None => format!("{LIMIT_ICON} "),
        };
        return Some((badge, palette.peach));
    }
    if let Some(reminder) = row.todo.as_ref().and_then(|todo| todo.reminder.as_deref()) {
        return Some((format!("◷ {reminder} "), todo_mark_color(palette)));
    }
    let (shown_from, warn_from) = row.insight.context_levels();
    let context = row.insight.context.filter(|tokens| *tokens >= shown_from)?;
    let color = if context >= warn_from {
        palette.peach
    } else {
        palette.overlay0
    };
    Some((format!("{} ", view::format_tokens(context)), color))
}

fn put_text(buffer: &mut Buffer, x: u16, y: u16, width: u16, text: &str, style: Style) {
    for (offset, character) in text.chars().take(width as usize).enumerate() {
        if let Some(cell) = buffer.cell_mut((x + offset as u16, y)) {
            cell.set_char(character).set_style(style);
        }
    }
}

fn display_width(text: &str) -> usize {
    unicode_width::UnicodeWidthStr::width(text)
}

fn sidebar_status_text(status: crate::api::schema::AgentStatus) -> &'static str {
    use crate::api::schema::AgentStatus;
    match status {
        AgentStatus::Blocked => "blocked",
        AgentStatus::Done => "done",
        AgentStatus::Working => "working",
        AgentStatus::Idle | AgentStatus::Unknown => "idle",
    }
}
