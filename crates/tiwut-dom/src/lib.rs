pub mod css;
pub mod dom;
pub mod html;
pub mod ua;

pub use css::{compute_styles, matches_selector_str, parse_stylesheet, ComputedStyle, CssColor, Display, Stylesheet};
pub use dom::{Document, NodeId, NodeKind};
pub use html::{parse_fragment, parse_html, parse_html_with_scripting};
pub use ua::ua_stylesheet;
