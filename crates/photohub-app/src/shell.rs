//! 应用外壳：自绘标题栏（macOS 红绿灯）、可展开/收缩的左侧快捷栏、底部状态栏。

use std::sync::{Arc, OnceLock};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Icon, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::*;
use gpui_kit::{Context, FontWeight, SharedString, Window};

use crate::app::{AppView, Page};
use crate::gallery::GalPhase;
use crate::pixiv::PixivPhase;
use crate::util::*;
use crate::theme::*;

/// 圆点红绿灯按钮。激活窗口时显示彩色，失焦时统一变灰。
fn traffic_light(
    kind: &'static str,
    glyph: &'static str,
    base: u32,
    border: u32,
    active_win: bool,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> impl IntoElement {
    let group = SharedString::from(format!("tl-{kind}"));
    let fill = if active_win { base } else { BORDER_STRONG };
    let edge = if active_win { border } else { BORDER };
    let glyph_el = div()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.0))
        .line_height(px(12.0))
        .font_weight(FontWeight::BOLD)
        .text_color(rgba(0x000000a6))
        .when(!active_win, |d| d.opacity(0.0))
        .when(active_win, |d| {
            d.opacity(0.0)
                .group_hover(group.clone(), |s| s.opacity(1.0))
        })
        .child(glyph);

    div()
        .id(SharedString::from(format!("tl-{kind}")))
        .group(group)
        .size(px(24.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_click(on_click)
        .child(
            div()
                .size(px(12.0))
                .rounded_full()
                .bg(rgb(fill))
                .border_1()
                .border_color(rgb(edge))
                .flex()
                .items_center()
                .justify_center()
                .child(glyph_el),
        )
}

fn brand_mark(size: f32) -> gpui_kit::Img {
    static BRAND: OnceLock<Arc<gpui_kit::Image>> = OnceLock::new();
    let image = BRAND.get_or_init(|| {
        Arc::new(gpui_kit::Image::from_bytes(
            gpui_kit::ImageFormat::Png,
            include_bytes!("../assets/liaphotos.png").to_vec(),
        ))
    });
    img(image.clone()).size(px(size)).flex_shrink_0()
}

fn pixiv_badge(dot_color: u32, size: f32, ring_color: u32) -> impl IntoElement {
    let dot = if size > 30.0 { 10.0 } else { 9.0 };
    div()
        .relative()
        .flex_shrink_0()
        .size(px(size))
        .child(
            div()
                .size(px(size))
                .rounded_full()
                .bg(rgb(PIXIV_BLUE))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_size(px(size * 0.46))
                        .text_color(rgb(0xffffff))
                        .child("P"),
                ),
        )
        .child(
            div()
                .absolute()
                .right(px(-1.0))
                .bottom(px(-1.0))
                .size(px(dot))
                .rounded_full()
                .bg(rgb(dot_color))
                .border_2()
                .border_color(rgb(ring_color)),
        )
}

impl AppView {
    /// (状态点颜色, 浅色底, 徽标文字, 说明文字)
    fn pixiv_status(&self) -> (u32, u32, &'static str, &'static str) {
        match self.pixiv.phase {
            PixivPhase::Checking => (TEXT_FAINT, BG_HOVER, "连接中", "正在检查 Pixiv 登录状态…"),
            PixivPhase::Login => (WARN_AMBER, WARNING_BG, "未登录", "登录后可浏览关注画师"),
            PixivPhase::Ready => (OK_GREEN, SUCCESS_BG, "已连接", "Pixiv 阅读器就绪"),
        }
    }

    pub fn render_titlebar(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let active = window.is_window_active();
        let page_name = match self.page {
            Page::Gallery => "图库",
            Page::Pixiv => "Pixiv",
        };

        let lights = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .h_full()
            .child(traffic_light(
                "min",
                "−",
                0xfebc2e,
                0xdfa023,
                active,
                |_, window, _| window.minimize_window(),
            ))
            .child(traffic_light(
                "zoom",
                "+",
                0x28c840,
                0x1eaf34,
                active,
                |_, window, _| toggle_window_zoom(window),
            ))
            .child(traffic_light(
                "close",
                "×",
                0xff5f57,
                0xe0443c,
                active,
                |_, window, _| window.remove_window(),
            ));

        // 只有空白区域负责拖动窗口；按钮必须放在拖动区域之外，否则 Windows 的
        // HTCAPTION 命中测试会把点击吞掉。
        let drag = div()
            .id("titlebar-drag")
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .flex()
            .items_center()
            .gap(px(7.0))
            .pl(px(4.0))
            .window_control_area(WindowControlArea::Drag)
            .child(brand_mark(23.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(crate::APP_NAME),
            )
            .child(Icon::new(IconName::ChevronRight).with_size(px(12.0)).text_color(rgb(TEXT_FAINT)))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(TEXT))
                    .child(page_name),
            );

        let (dot, _, chip, _) = self.pixiv_status();
        let pixiv_chip = div()
            .id("titlebar-pixiv")
            .flex()
            .items_center()
            .gap(px(5.0))
            .px(px(9.0))
            .py(px(3.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(BG))
            .text_size(px(11.0))
            .text_color(rgb(TEXT_SECONDARY))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT)))
            .on_click(cx.listener(|this, _, _, cx| this.switch_page(Page::Pixiv, cx)))
            .child(div().size(px(6.0)).rounded_full().bg(rgb(dot)))
            .child(format!("Pixiv {chip}"));

        let busy = match self.page {
            Page::Gallery => self.gal.syncing,
            Page::Pixiv => self.pixiv.switching || self.pixiv.phase == PixivPhase::Checking,
        };
        let refresh = div()
            .id("titlebar-refresh")
            .size(px(28.0))
            .rounded(px(6.0))
            .flex()
            .items_center()
            .justify_center()
            .text_color(rgb(TEXT_SECONDARY))
            .when(!busy, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT)))
            })
            .on_click(cx.listener(|this, _, _, cx| match this.page {
                Page::Gallery => {
                    if this.gal.phase == GalPhase::Ready && !this.gal.syncing {
                        this.gal_reload(cx);
                    }
                }
                Page::Pixiv => {
                    if this.pixiv.phase == PixivPhase::Ready && !this.pixiv.switching {
                        this.pixiv_on_refresh(cx);
                    }
                }
            }))
            .child(
                Icon::new(IconName::RefreshCw)
                    .with_size(px(15.0))
                    .text_color(rgb(TEXT_SECONDARY)),
            );

        div()
            .id("titlebar")
            .h(px(TITLEBAR_H))
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .pl(px(16.0))
            .pr(px(10.0))
            .gap(px(12.0))
            .child(drag)
            .child(pixiv_chip)
            .child(refresh)
            .child(lights)
            .into_any_element()
    }

    fn sidebar_toggle_btn(&self, icon: IconName, cx: &mut Context<Self>) -> gpui_kit::Stateful<gpui_kit::Div> {
        div()
            .id("sidebar-toggle")
            .size(px(28.0))
            .flex_shrink_0()
            .rounded(px(8.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(rgb(TEXT_SECONDARY))
            .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT)))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)))
            .child(
                Icon::new(icon)
                    .with_size(px(16.0))
                    .text_color(rgb(TEXT_SECONDARY)),
            )
    }

    fn nav_item(
        &self,
        page: Page,
        icon: IconName,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let active = self.page == page;
        let progress = self.sidebar_progress;
        let mut item = div()
            .id(SharedString::from(format!("nav-{label}")))
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(10.0))
            .h(px(44.0 - 10.0 * progress))
            .px(px(13.0 - 3.0 * progress))
            .rounded(px(8.0 - 2.0 * progress))
            .overflow_hidden()
            .cursor_pointer()
            .when(active, |d| d.bg(rgb(ACCENT_SOFT)).text_color(rgb(ACCENT)))
            .when(!active, |d| {
                d.text_color(rgb(TEXT_SECONDARY)).hover(|s| {
                    s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT))
                })
            });
        if !active {
            item = item.on_click(cx.listener(move |this, _, _, cx| this.switch_page(page, cx)));
        }
        item.child(
            div().flex().flex_shrink_0().child(
                Icon::new(icon)
                    .with_size(px(18.0 - progress))
                    .text_color(rgb(if active { ACCENT } else { TEXT_SECONDARY })),
            ),
        )
        .child(
            div()
                .whitespace_nowrap()
                .text_size(px(13.0))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .opacity(((progress - 0.2) / 0.55).clamp(0.0, 1.0))
                .child(label),
        )
    }

    /// 侧栏左下角的 Pixiv 登录卡片（展开态）。
    fn sidebar_auth_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let (dot, soft, chip, sub) = self.pixiv_status();
        let mut card = div()
            .id("pixiv-auth-card")
            .rounded(px(9.0))
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(BG))
            .p(px(10.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.0))
                    .child(pixiv_badge(dot, 30.0, BG))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT))
                                            .child("Pixiv"),
                                    )
                                    .child(
                                        div()
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(rgb(soft))
                                            .text_color(rgb(dot))
                                            .text_size(px(10.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(chip),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(TEXT_FAINT))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(sub),
                            ),
                    ),
            );

        let action: AnyElement = match self.pixiv.phase {
            PixivPhase::Checking => Button::new("side-pixiv-btn")
                .secondary()
                .small()
                .w_full()
                .label("连接中…")
                .disabled(true)
                .into_any_element(),
            PixivPhase::Login => Button::new("side-pixiv-btn")
                .primary()
                .small()
                .w_full()
                .label("登录 Pixiv")
                .on_click(cx.listener(|this, _, _, cx| this.switch_page(Page::Pixiv, cx)))
                .into_any_element(),
            PixivPhase::Ready => {
                let on_pixiv = self.page == Page::Pixiv;
                Button::new("side-pixiv-btn")
                    .secondary()
                    .small()
                    .w_full()
                    .label(if on_pixiv { "刷新内容" } else { "打开阅读器" })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if on_pixiv {
                            this.pixiv_on_refresh(cx);
                        } else {
                            this.switch_page(Page::Pixiv, cx);
                        }
                    }))
                    .into_any_element()
            }
        };
        card = card.child(action);
        card.into_any_element()
    }

    /// 侧栏左下角的 Pixiv 登录徽标（收缩态）。
    fn sidebar_auth_mini(&self, cx: &mut Context<Self>) -> AnyElement {
        let (dot, _, _, _) = self.pixiv_status();
        div()
            .id("pixiv-auth-mini")
            .size(px(44.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(BG))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(rgb(BG_HOVER)).border_color(rgb(BORDER_STRONG)))
            .on_click(cx.listener(|this, _, _, cx| this.switch_page(Page::Pixiv, cx)))
            .child(pixiv_badge(dot, 28.0, BG))
            .into_any_element()
    }

    pub fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let progress = self.sidebar_progress;
        let toggle_icon = if self.sidebar_expanded {
            IconName::PanelLeftClose
        } else {
            IconName::PanelLeftOpen
        };
        let header = div()
            .relative()
            .h(px(28.0 + 8.0 * progress))
            .flex_shrink_0()
            .flex()
            .items_center()
            .overflow_hidden()
            .child(
                div()
                    .pl(px(8.0))
                    .whitespace_nowrap()
                    .text_size(px(11.0))
                    .text_color(rgb(TEXT_FAINT))
                    .opacity(((progress - 0.3) / 0.55).clamp(0.0, 1.0))
                    .child("工作区"),
            )
            .child(
                div()
                    .absolute()
                    .right(px(8.0 * (1.0 - progress)))
                    .top(px(4.0 * progress))
                    .child(self.sidebar_toggle_btn(toggle_icon, cx)),
            );

        div()
            .id("sidebar")
            .w(px(self.sidebar_w()))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(CHROME_BG))
            .flex()
            .flex_col()
            .overflow_hidden()
            .p(px(8.0 + 2.0 * progress))
            .child(header)
            .child(div().h(px(6.0 + 4.0 * progress)).flex_shrink_0())
            .child(self.nav_item(Page::Gallery, IconName::Images, "本地图库", cx))
            .child(div().h(px(4.0 - 2.0 * progress)))
            .child(self.nav_item(Page::Pixiv, IconName::Palette, "Pixiv", cx))
            .child(div().flex_1())
            .child(if progress >= 0.55 {
                div()
                    .w(px(SIDEBAR_W - 20.0))
                    .flex_shrink_0()
                    .opacity(((progress - 0.55) / 0.4).clamp(0.0, 1.0))
                    .child(self.sidebar_auth_card(cx))
            } else {
                div()
                    .flex_shrink_0()
                    .opacity((1.0 - progress / 0.55).clamp(0.0, 1.0))
                    .child(self.sidebar_auth_mini(cx))
            })
            .into_any_element()
    }

    pub fn render_statusbar(&self) -> AnyElement {
        let sep = || div().w(px(1.0)).h(px(10.0)).bg(rgb(BORDER_STRONG));
        let item = |icon: IconName, text: &str| -> AnyElement {
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(Icon::new(icon).with_size(px(12.0)).text_color(rgb(TEXT_FAINT)))
                .child(div().child(text.to_string()))
                .into_any_element()
        };

        let (icon, status) = match self.page {
            Page::Gallery => {
                let status = match self.gal.phase {
                    GalPhase::Boot => "正在打开图库".to_owned(),
                    GalPhase::Ready if self.gal.syncing => "正在同步图库".to_owned(),
                    GalPhase::Ready if self.gal.loading => "正在加载图片".to_owned(),
                    GalPhase::Ready => format!("已加载 {} / {} 张", self.gal.images.len(), self.gal.total),
                    _ if self.gal.setup_busy => "正在扫描文件夹".to_owned(),
                    _ => "等待选择图片文件夹".to_owned(),
                };
                (IconName::Images, status)
            }
            Page::Pixiv => {
                let status = match self.pixiv.phase {
                    PixivPhase::Ready if self.pixiv.switching => "正在切换内容".to_owned(),
                    PixivPhase::Ready => format!("已加载 {} 件作品", self.pixiv.lite.len()),
                    _ => self.pixiv_status().3.to_owned(),
                };
                (IconName::Palette, status)
            }
        };
        let left = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(item(icon, &status));

        let right = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(concat!("v", env!("CARGO_PKG_VERSION")))
            .child(sep())
            .child(item(IconName::Clock, &self.clock));

        div()
            .id("statusbar")
            .h(px(STATUSBAR_H))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .px(px(14.0))
            .text_size(px(11.0))
            .text_color(rgb(TEXT_FAINT))
            .child(left)
            .child(right)
            .into_any_element()
    }
}
