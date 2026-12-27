use crate::theme::*;
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::time::{Duration, Instant};

pub struct Motion {
    from: f32,
    pub target: f32,
    started: Instant,
    duration: Duration,
}

impl Motion {
    pub fn new(from: f32, target: f32, millis: u64, cx: &App) -> Self {
        Self {
            from,
            target,
            started: Instant::now(),
            duration: Duration::from_millis(if cx.reduce_motion() || from == target {
                0
            } else {
                millis
            }),
        }
    }

    pub fn is_running(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) < self.duration
    }

    pub fn value(&self, now: Instant) -> f32 {
        if !self.is_running(now) {
            return self.target;
        }
        let progress = now.saturating_duration_since(self.started).as_secs_f32()
            / self.duration.as_secs_f32();
        let eased = progress * progress * (3.0 - 2.0 * progress);
        self.from + (self.target - self.from) * eased
    }
}

pub fn setup_panel(width: f32, icon: IconName, title: &'static str) -> Div {
    div()
        .w(px(width))
        .flex_shrink_0()
        .p(px(32.0))
        .border_1()
        .border_color(rgb(BORDER))
        .rounded(px(12.0))
        .bg(rgb(BG))
        .shadow_sm()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(Icon::new(icon).with_size(px(21.0)).text_color(rgb(ACCENT)))
                .child(
                    div()
                        .text_size(px(20.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                ),
        )
}

pub fn image_count(count: impl std::fmt::Display) -> Div {
    div()
        .ml(px(8.0))
        .px(px(6.0))
        .py(px(1.0))
        .rounded(px(5.0))
        .bg(rgb(BG_SUBTLE))
        .text_size(px(12.0))
        .font_weight(FontWeight::NORMAL)
        .text_color(rgb(TEXT_SECONDARY))
        .child(format!("{count} 张"))
}

pub fn segmented_control() -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(rgb(BG_SUBTLE))
}

pub fn pill(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    active: bool,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .px(px(10.0))
        .py(px(3.0))
        .line_height(px(16.0))
        .border_1()
        .rounded(px(5.0))
        .text_size(px(12.0))
        .when(active, |view| {
            view.bg(rgb(BG))
                .shadow_sm()
                .border_color(rgb(BORDER))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(ACCENT))
        })
        .when(!active, |view| {
            view.cursor_pointer()
                .border_color(rgb(BG_SUBTLE))
                .text_color(rgb(TEXT_SECONDARY))
                .hover(|style| style.bg(rgb(BG_HOVER)).text_color(rgb(TEXT)))
                .on_click(handler)
        })
        .child(label.into())
}

pub fn notice_box(text: impl Into<SharedString>, kind: &str) -> Div {
    let (border, bg, fg) = match kind {
        "warn" => (WARNING_BORDER, WARNING_BG, WARN_AMBER),
        "error" => (ERROR_BORDER, ERROR_BG, DANGER),
        _ => (SUCCESS_BORDER, SUCCESS_BG, OK_GREEN),
    };
    div()
        .mt(px(14.0))
        .px(px(12.0))
        .py(px(9.0))
        .border_1()
        .border_color(rgb(border))
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .rounded(px(6.0))
        .text_size(px(12.0))
        .line_height(px(20.0))
        .child(text.into())
}

pub fn code_span(text: impl Into<SharedString>) -> Div {
    div()
        .px(px(5.0))
        .py(px(1.0))
        .rounded(px(4.0))
        .bg(rgb(BG_SUBTLE))
        .font_family("Consolas")
        .text_size(px(12.0))
        .text_color(rgb(TEXT))
        .child(text.into())
}

pub fn preview_info(width: f32, height: f32) -> Div {
    div()
        .relative()
        .w(px(width))
        .h(px(height))
        .overflow_hidden()
        .rounded_b(px(10.0))
        .bg(rgb(BG))
        .border_1()
        .border_color(rgb(BORDER))
        .shadow_sm()
}

pub fn preview_action(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(36.0))
        .rounded(px(8.0))
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(BG))
        .border_1()
        .border_color(rgb(BORDER))
        .shadow_sm()
        .text_color(rgb(TEXT_SECONDARY))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(BG_SUBTLE)).text_color(rgb(TEXT)))
}

// 保留整条边缘的点击区域，只在翻页提示下铺白底，避免遮住照片。
pub fn preview_nav(id: &'static str, left: bool, opacity: f32) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .when(left, |d| d.left(px(0.0)))
        .when(!left, |d| d.right(px(0.0)))
        .top(px(0.0))
        .bottom(px(0.0))
        .w(px(120.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .opacity(opacity)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(rgb(BG))
                .border_1()
                .border_color(rgb(BORDER))
                .shadow_sm()
                .text_size(px(13.0))
                .text_color(rgb(TEXT))
                .when(left, |d| {
                    d.child(Icon::new(IconName::ChevronLeft).with_size(px(16.0)))
                })
                .child(if left { "上一张" } else { "下一张" })
                .when(!left, |d| {
                    d.child(Icon::new(IconName::ChevronRight).with_size(px(16.0)))
                }),
        )
}
