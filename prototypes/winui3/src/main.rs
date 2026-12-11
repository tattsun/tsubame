//! A prototype for TSU-53, not shipped and not in the package: the first
//! page (全般) of the settings window in WinUI 3, the toolkit of Windows 11's
//! own Settings, from Rust through Microsoft's windows-reactor (a preview).
//!
//! It shows the model's first page (`PAGES[0]`) with made-up values and
//! changes nothing: no engine host is asked or told anything. The controls
//! are WinUI's own (NavigationView, ComboBox, ToggleSwitch, Button), so UI
//! Automation, the keyboard, high contrast and text input are WinUI's.
//!
//! ```text
//! tsubame-settings-prototype-winui3 [--theme light|dark]
//! ```

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("tsubame-settings-prototype-winui3 only does something on Windows");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let theme = match args
        .windows(2)
        .find(|pair| pair[0] == "--theme")
        .map(|pair| pair[1].as_str())
    {
        Some("dark") => Theme::Dark,
        Some("light") => Theme::Light,
        _ => Theme::System,
    };
    if let Err(error) = windows_reactor::App::run_component::<page::Settings>(theme) {
        eprintln!("the window could not be shown: {error:?}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    System,
    Light,
    Dark,
}

/// Strips what the window does not show of a label: the access key in
/// brackets (`(&M)`), a lone `&`, a trailing colon or ellipsis. WinUI shows
/// access keys as key tips when Alt is pressed, not in the label.
#[cfg_attr(not(windows), allow(dead_code))]
fn shown_label(label: &str) -> String {
    let mut out = String::new();
    let mut rest = label;
    while let Some(start) = rest.find("(&") {
        let after = &rest[start + 2..];
        let mut chars = after.chars();
        match (chars.next(), chars.next()) {
            (Some(key), Some(')')) => {
                out.push_str(&rest[..start]);
                rest = &after[key.len_utf8() + 1..];
            }
            _ => {
                out.push_str(&rest[..start + 2]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    let out = out
        .replace("&&", "\u{0}")
        .replace('&', "")
        .replace('\u{0}', "&");
    out.trim_end()
        .trim_end_matches("...")
        .trim_end_matches(':')
        .trim_end()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::shown_label;

    #[test]
    fn labels_lose_their_access_keys() {
        assert_eq!(
            shown_label("ローマ字入力・かな入力(&M):"),
            "ローマ字入力・かな入力"
        );
        assert_eq!(shown_label("ローマ字テーブル(&R)..."), "ローマ字テーブル");
        assert_eq!(
            shown_label("プライベート モードにする(&P)"),
            "プライベート モードにする"
        );
    }
}

#[cfg(windows)]
mod page {
    use std::rc::Rc;

    use tsubame_settings::settings::{Action, Choice, Count, Item, PAGES, Toggle};
    use tsubame_settings::text::{self, Lang, T};
    use windows_reactor::*;
    use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW};

    use super::{Theme, shown_label};

    const LANG: Lang = Lang::Ja;

    /// Segoe Fluent Icons, one per page of `PAGES`.
    const PAGE_ICONS: [&str; 6] = [
        "\u{E713}", // Settings
        "\u{E765}", // KeyboardClassic
        "\u{E8D2}", // Font
        "\u{EA80}", // Lightbulb
        "\u{E82D}", // Dictionary
        "\u{E99A}", // Robot
    ];

    fn item_icon(item: Item) -> &'static str {
        match item {
            Item::Choice(Choice::InputMethod) => "\u{E765}",
            Item::Action(Action::RomajiTable) => "\u{E8C1}", // Characters
            Item::Toggle(Toggle::PrivateMode) => "\u{E727}", // InPrivate
            Item::Toggle(_) => "\u{E8D2}",
            Item::Choice(_) => "\u{E713}",
            Item::Action(_) => "\u{E8A5}",
            Item::Count(_) | Item::NeuralLane => "\u{E946}",
        }
    }

    fn high_contrast() -> bool {
        let mut info = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        // SAFETY: the structure is valid for writing and its size is given.
        let ok = unsafe {
            SystemParametersInfoW(SPI_GETHIGHCONTRAST, info.cbSize, (&raw mut info).cast(), 0)
        };
        ok != 0 && info.dwFlags & HCF_HIGHCONTRASTON != 0
    }

    #[derive(Debug, Clone)]
    pub enum Message {
        Page(Option<Rc<str>>),
        Choice(usize, Option<usize>),
        Toggle(usize, bool),
        /// A card that opens another window (not in the prototype).
        Action,
    }

    /// Made-up values: nothing here talks to the engine host.
    pub struct Settings {
        page: usize,
        choices: Vec<Option<usize>>,
        toggles: Vec<bool>,
        dark: bool,
        high_contrast: bool,
    }

    impl Component for Settings {
        type Input = Theme;
        type Message = Message;

        fn create(theme: &Theme, _context: &ComponentContext<Self>) -> Self {
            let items = PAGES[0].groups.iter().flat_map(|g| g.items).count();
            Settings {
                page: 0,
                choices: vec![Some(0); items],
                toggles: vec![false; items],
                dark: *theme == Theme::Dark,
                high_contrast: high_contrast(),
            }
        }

        fn update(&mut self, message: Message, _context: &ComponentContext<Self>) {
            match message {
                Message::Page(tag) => {
                    self.page = tag.and_then(|t| t.parse().ok()).unwrap_or(0);
                }
                Message::Choice(index, value) => self.choices[index] = value,
                Message::Toggle(index, on) => self.toggles[index] = on,
                Message::Action => {}
            }
        }

        fn view(&self, theme: &Theme, context: &mut ViewContext<Self>) -> View {
            context.window_visuals(
                WindowVisuals::new()
                    .backdrop(SystemBackdrop::Mica)
                    .theme(match theme {
                        Theme::System => WindowTheme::System,
                        Theme::Light => WindowTheme::Light,
                        Theme::Dark => WindowTheme::Dark,
                    })
                    .client_size(880.0, 540.0),
            );
            let items: Vec<View> = PAGES
                .iter()
                .enumerate()
                .map(|(index, page)| {
                    NavigationViewItem::new()
                        .content(page.title.get(LANG))
                        .icon(Icon::font(
                            PAGE_ICONS.get(index).copied().unwrap_or("\u{E713}"),
                        ))
                        .tag(index.to_string())
                        .is_selected(index == self.page)
                        .into()
                })
                .collect();
            let navigation = NavigationView::new()
                .pane_display_mode(NavigationViewPaneDisplayMode::Left)
                .is_back_button_visible(NavigationViewBackButtonVisible::Collapsed)
                .is_settings_visible(false)
                .is_pane_toggle_button_visible(false)
                .open_pane_length(280.0)
                .menu_items(items)
                .on_selected_tag_changed(context.callback(Message::Page))
                .content(self.page_view(context));
            context.window_frame(T::SettingsTitle.get(LANG), navigation)
        }
    }

    impl Settings {
        /// Secondary text: WinUI's TextFillColorSecondary over the card,
        /// or the system's colour in high contrast (none set).
        fn secondary(&self, text: TextBlock) -> TextBlock {
            if self.high_contrast {
                return text;
            }
            let color = if self.dark {
                Color {
                    a: 0xC5,
                    r: 0xFF,
                    g: 0xFF,
                    b: 0xFF,
                }
            } else {
                Color {
                    a: 0x9E,
                    r: 0x00,
                    g: 0x00,
                    b: 0x00,
                }
            };
            text.foreground(color)
        }

        fn page_view(&self, context: &mut ViewContext<Self>) -> View {
            let page = &PAGES[0];
            let mut children: Vec<View> = vec![
                TextBlock::new()
                    .text(page.title.get(LANG))
                    .font_size(28.0)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .automation_heading_level(AutomationHeadingLevel::Level1)
                    .margin(Thickness::new(0.0, 0.0, 0.0, 8.0))
                    .into(),
            ];
            let mut index = 0;
            for group in page.groups {
                children.push(
                    TextBlock::new()
                        .text(group.title.get(LANG))
                        .font_size(14.0)
                        .font_weight(FontWeight::SEMI_BOLD)
                        .automation_heading_level(AutomationHeadingLevel::Level2)
                        .margin(Thickness::new(2.0, 20.0, 0.0, 4.0))
                        .into(),
                );
                for &item in group.items {
                    children.push(self.card(item, index, context));
                    index += 1;
                }
            }
            ScrollViewer::new()
                .content(
                    StackPanel::new()
                        .spacing(4.0)
                        .margin(Thickness::new(36.0, 12.0, 36.0, 24.0))
                        .max_width(1000.0)
                        .children(children),
                )
                .into()
        }

        /// One item as a card: icon, header and explanation on the left,
        /// the control on the right; an action is a card that is a button.
        fn card(&self, item: Item, index: usize, context: &mut ViewContext<Self>) -> View {
            let label = text::item_label(LANG, item);
            let header = shown_label(label);
            let help = text::item_help(LANG, item);
            let mut texts: Vec<View> = vec![
                TextBlock::new()
                    .text(match item {
                        Item::Count(count) => text::count(LANG, count, Some(made_up(count))),
                        Item::NeuralLane => text::neural_state(LANG, None),
                        _ => header.clone(),
                    })
                    .text_wrapping(TextWrapping::Wrap)
                    .into(),
            ];
            if let Some(help) = help {
                texts.push(
                    self.secondary(
                        TextBlock::new()
                            .text(help)
                            .font_size(12.0)
                            .text_wrapping(TextWrapping::Wrap),
                    )
                    .into(),
                );
            }
            let icon = FontIcon::new()
                .glyph(item_icon(item))
                .font_size(20.0)
                .margin(Thickness::new(0.0, 0.0, 16.0, 0.0))
                .vertical_alignment(VerticalAlignment::Center);
            let texts = StackPanel::new()
                .spacing(2.0)
                .vertical_alignment(VerticalAlignment::Center)
                .grid_column(1)
                .children(texts);
            let control: Option<View> = match item {
                Item::Choice(choice) => Some(
                    ComboBox::new()
                        .items_source(
                            choice
                                .values()
                                .iter()
                                .map(|value| text::choice_value(LANG, choice, value)),
                        )
                        .selected_index(self.choices[index])
                        .on_selection_changed(context.callback(move |v| Message::Choice(index, v)))
                        .automation_name(&header)
                        .min_width(160.0)
                        .grid_column(2)
                        .vertical_alignment(VerticalAlignment::Center)
                        .margin(Thickness::new(16.0, 0.0, 0.0, 0.0))
                        .into(),
                ),
                Item::Toggle(_) => Some(
                    ToggleSwitch::new()
                        .is_on(self.toggles[index])
                        .on_content("オン")
                        .off_content("オフ")
                        .on_toggled(context.callback(move |on| Message::Toggle(index, on)))
                        .automation_name(&header)
                        .grid_column(2)
                        .vertical_alignment(VerticalAlignment::Center)
                        .margin(Thickness::new(16.0, 0.0, -36.0, 0.0))
                        .into(),
                ),
                Item::Action(_) => Some(
                    FontIcon::new()
                        .glyph("\u{E76C}") // ChevronRight
                        .font_size(12.0)
                        .grid_column(2)
                        .vertical_alignment(VerticalAlignment::Center)
                        .margin(Thickness::new(16.0, 0.0, 0.0, 0.0))
                        .into(),
                ),
                Item::Count(_) | Item::NeuralLane => None,
            };
            let mut row: Vec<View> = vec![icon.into(), texts.into()];
            row.extend(control);
            let grid = Grid::new()
                .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                .children(row);
            if let Item::Action(_) = item {
                return Button::new()
                    .content(grid)
                    .on_click(context.message(Message::Action))
                    .automation_name(&header)
                    .background(ThemeBrush::CardBackground)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Stretch)
                    .padding(Thickness::new(16.0, 12.0, 16.0, 12.0))
                    .min_height(if help.is_some() { 68.0 } else { 52.0 })
                    .into();
            }
            Border::new()
                .background(ThemeBrush::CardBackground)
                .border_brush(ThemeBrush::CardStroke)
                .border_thickness(1.0)
                .corner_radius(4.0)
                .padding(Thickness::new(16.0, 12.0, 16.0, 12.0))
                .min_height(if help.is_some() { 68.0 } else { 52.0 })
                .content(grid)
                .into()
        }
    }

    fn made_up(count: Count) -> u32 {
        match count {
            Count::Entries => 12,
            Count::Lessons => 345,
            Count::History => 67,
        }
    }
}
