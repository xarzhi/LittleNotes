//! 共享的小组件与视觉辅助函数。

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::{Icon, Selectable as _, Sizable as _};
use gpui_kit::{
    App, Div, ElementId, Hsla, Image, ImageFormat, ImageSource, IntoElement, ParentElement as _,
    SharedString, Styled as _, div, img, px,
};

use crate::model::NoteColor;
use crate::theme::{Palette, c, swatch_color};

pub fn icon(name: IconName, size: f32, color: Hsla) -> Icon {
    Icon::new(name).size(px(size)).text_color(color)
}

/// 预渲染的不同像素尺寸 Logo（由 `assets/logo.png` 1024px 母版经 Lanczos 高质量
/// 下采样得到，圆角比例与原图一致）。
///
/// 标题栏里 Logo 只显示 18–22px，而 GPU 直接用双线性采样把 512px 纹理缩到 20 多
/// 像素会严重发糊；改为按“显示尺寸 × 缩放因子”得到的物理像素数就近选一档纹理，
/// 基本保持 1:1 采样，高分屏下也清晰。
static LOGO_LADDER: &[(u32, &[u8])] = &[
    (16, include_bytes!("../assets/logo/logo_16.png")),
    (20, include_bytes!("../assets/logo/logo_20.png")),
    (24, include_bytes!("../assets/logo/logo_24.png")),
    (28, include_bytes!("../assets/logo/logo_28.png")),
    (32, include_bytes!("../assets/logo/logo_32.png")),
    (36, include_bytes!("../assets/logo/logo_36.png")),
    (40, include_bytes!("../assets/logo/logo_40.png")),
    (44, include_bytes!("../assets/logo/logo_44.png")),
    (48, include_bytes!("../assets/logo/logo_48.png")),
    (52, include_bytes!("../assets/logo/logo_52.png")),
    (56, include_bytes!("../assets/logo/logo_56.png")),
    (60, include_bytes!("../assets/logo/logo_60.png")),
    (64, include_bytes!("../assets/logo/logo_64.png")),
    (72, include_bytes!("../assets/logo/logo_72.png")),
    (80, include_bytes!("../assets/logo/logo_80.png")),
    (96, include_bytes!("../assets/logo/logo_96.png")),
    (128, include_bytes!("../assets/logo/logo_128.png")),
    (192, include_bytes!("../assets/logo/logo_192.png")),
    (256, include_bytes!("../assets/logo/logo_256.png")),
];

/// 取最接近但不小于目标物理像素的 Logo 纹理（超出最大档位则用最大档）。
fn logo_image(physical_px: f32) -> Arc<Image> {
    let idx = LOGO_LADDER
        .iter()
        .position(|(s, _)| *s as f32 >= physical_px)
        .unwrap_or(LOGO_LADDER.len() - 1);
    let (tex_size, bytes) = LOGO_LADDER[idx];
    static CACHE: OnceLock<Mutex<HashMap<u32, Arc<Image>>>> = OnceLock::new();
    let mut cache = CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache
        .entry(tex_size)
        .or_insert_with(|| {
            Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))
        })
        .clone()
}

/// 应用标志：编译期内嵌的圆角猫咪 Logo。
///
/// 原图（项目根目录的 `logo.png`）右下角带有水印，已裁掉水印区域并居中裁剪成
/// 圆角正方形；按窗口缩放因子选择预渲染档位，安装或拷贝 exe 后也不依赖外部图片。
pub fn logo_mark(size: f32, scale_factor: f32) -> impl IntoElement {
    let image = logo_image((size * scale_factor).max(size));
    img(ImageSource::Image(image))
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
}

/// 工具栏图标按钮：统一尺寸、悬停与激活样式。
///
/// 未激活时使用 Ghost 变体；激活时使用自定义变体，以纸张强调色着色。
pub fn icon_button(
    cx: &App,
    id: impl Into<ElementId>,
    icon_name: IconName,
    tooltip: &'static str,
    active: bool,
    active_color: Hsla,
    active_bg: Hsla,
    idle_color: Hsla,
) -> Button {
    let color = if active { active_color } else { idle_color };
    let base = Button::new(id)
        .small()
        .compact()
        .icon(icon(icon_name, 16., color))
        .tooltip(SharedString::from(tooltip));

    if active {
        let custom = ButtonCustomVariant::new(cx)
            .color(active_color)
            .foreground(active_color)
            .hover(active_bg)
            .active(active_bg);
        base.custom(custom).selected(true)
    } else {
        base.ghost().text_color(idle_color)
    }
}

/// 小圆点。
pub fn dot(color: Hsla, size: f32) -> Div {
    div().size(px(size)).rounded_full().bg(color).flex_shrink_0()
}

/// 空白状态里的便签插画：三张错落的彩色纸片。
pub fn note_illustration(p: &Palette, dark: bool) -> Div {
    let back_a = swatch_color(NoteColor::Peach, dark);
    let back_b = swatch_color(NoteColor::Sky, dark);
    let front = swatch_color(NoteColor::Cream, dark);
    let ink = c(if dark { 0x2A2118 } else { 0x5A4520 });

    div()
        .relative()
        .w(px(156.))
        .h(px(126.))
        .child(
            div()
                .absolute()
                .left(px(8.))
                .top(px(18.))
                .size(px(84.))
                .rounded(px(14.))
                .bg(back_b.opacity(0.55))
                .border_1()
                .border_color(back_b.opacity(0.35))
                .shadow_sm(),
        )
        .child(
            div()
                .absolute()
                .right(px(8.))
                .top(px(10.))
                .size(px(84.))
                .rounded(px(14.))
                .bg(back_a.opacity(0.55))
                .border_1()
                .border_color(back_a.opacity(0.35))
                .shadow_sm(),
        )
        .child(
            div()
                .absolute()
                .left(px(36.))
                .top(px(28.))
                .w(px(92.))
                .h(px(88.))
                .rounded(px(14.))
                .bg(if dark { c(0x3A3327) } else { c(0xFFF4D6) })
                .border_1()
                .border_color(if dark { c(0x514733) } else { c(0xEBD9AE) })
                .shadow_md()
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(7.))
                .child(div().w(px(36.)).h(px(5.)).rounded_full().bg(ink.opacity(0.72)))
                .child(div().w_full().h(px(4.)).rounded_full().bg(ink.opacity(0.24)))
                .child(div().w(px(44.)).h(px(4.)).rounded_full().bg(ink.opacity(0.24)))
                .child(div().w(px(28.)).h(px(4.)).rounded_full().bg(front.opacity(0.6))),
        )
        .child(div().absolute().left(px(118.)).top(px(14.)).child(dot(p.accent.opacity(0.85), 8.)))
        .child(div().absolute().left(px(10.)).top(px(88.)).child(dot(p.accent.opacity(0.45), 6.)))
}
