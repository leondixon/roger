use roger_core::{ObjectFit, ResolvedTokens, Size, ThemeMode};
use roger_layout::{Element, LayoutStyle};
use roger_state::logic::integrations::models::ModelBrand;

const CLAUDE_DARK_SVG: &str = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><g fill='%23d97757'>\
<rect x='11' y='1.5' width='2' height='10.5' rx='1' transform='rotate(0 12 12)'/>\
<rect x='11' y='3' width='2' height='9' rx='1' transform='rotate(34 12 12)'/>\
<rect x='11' y='2' width='2' height='10' rx='1' transform='rotate(60 12 12)'/>\
<rect x='11' y='3.4' width='2' height='8.6' rx='1' transform='rotate(94 12 12)'/>\
<rect x='11' y='1.6' width='2' height='10.4' rx='1' transform='rotate(120 12 12)'/>\
<rect x='11' y='2.8' width='2' height='9.2' rx='1' transform='rotate(154 12 12)'/>\
<rect x='11' y='1.8' width='2' height='10.2' rx='1' transform='rotate(180 12 12)'/>\
<rect x='11' y='3.2' width='2' height='8.8' rx='1' transform='rotate(214 12 12)'/>\
<rect x='11' y='1.5' width='2' height='10.5' rx='1' transform='rotate(240 12 12)'/>\
<rect x='11' y='2.9' width='2' height='9.1' rx='1' transform='rotate(274 12 12)'/>\
<rect x='11' y='2.2' width='2' height='9.8' rx='1' transform='rotate(300 12 12)'/>\
<rect x='11' y='3.3' width='2' height='8.7' rx='1' transform='rotate(334 12 12)'/>\
<circle cx='12' cy='12' r='2.2'/></g></svg>";

const CLAUDE_LIGHT_SVG: &str = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><g fill='%23c86443'>\
<rect x='11' y='1.5' width='2' height='10.5' rx='1' transform='rotate(0 12 12)'/>\
<rect x='11' y='3' width='2' height='9' rx='1' transform='rotate(34 12 12)'/>\
<rect x='11' y='2' width='2' height='10' rx='1' transform='rotate(60 12 12)'/>\
<rect x='11' y='3.4' width='2' height='8.6' rx='1' transform='rotate(94 12 12)'/>\
<rect x='11' y='1.6' width='2' height='10.4' rx='1' transform='rotate(120 12 12)'/>\
<rect x='11' y='2.8' width='2' height='9.2' rx='1' transform='rotate(154 12 12)'/>\
<rect x='11' y='1.8' width='2' height='10.2' rx='1' transform='rotate(180 12 12)'/>\
<rect x='11' y='3.2' width='2' height='8.8' rx='1' transform='rotate(214 12 12)'/>\
<rect x='11' y='1.5' width='2' height='10.5' rx='1' transform='rotate(240 12 12)'/>\
<rect x='11' y='2.9' width='2' height='9.1' rx='1' transform='rotate(274 12 12)'/>\
<rect x='11' y='2.2' width='2' height='9.8' rx='1' transform='rotate(300 12 12)'/>\
<rect x='11' y='3.3' width='2' height='8.7' rx='1' transform='rotate(334 12 12)'/>\
<circle cx='12' cy='12' r='2.2'/></g></svg>";

const GEMINI_SVG: &str = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'>\
<defs><linearGradient id='g' x1='0' y1='24' x2='24' y2='0' gradientUnits='userSpaceOnUse'>\
<stop offset='0' stop-color='%231c7dff'/><stop offset='0.55' stop-color='%236f7cf6'/><stop offset='1' stop-color='%23c084fc'/>\
</linearGradient></defs>\
<path fill='url(%23g)' d='M12 0C12 6.63 17.37 12 24 12C17.37 12 12 17.37 12 24C12 17.37 6.63 12 0 12C6.63 12 12 6.63 12 0Z'/></svg>";

pub fn brand_logo(brand: ModelBrand, size: f32, tokens: &ResolvedTokens) -> Option<Element> {
    let source = match brand {
        ModelBrand::Claude => match tokens.theme {
            ThemeMode::Dark => CLAUDE_DARK_SVG,
            ThemeMode::Light => CLAUDE_LIGHT_SVG,
        },
        ModelBrand::Gemini => GEMINI_SVG,
        _ => return None,
    };
    Some(
        Element::image(source, Size::new(size, size), ObjectFit::Contain)
            .with_style(LayoutStyle::default().w(size).h(size).shrink(0.0)),
    )
}
