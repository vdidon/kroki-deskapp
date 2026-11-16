//! Platforms without a reproduced engine (macOS: WKWebView over CoreText, not
//! a shipped target): no resolver, every label stays on Plotly's own chain.

use super::Choice;
use crate::glyphs::css::{CssFont, Family};

pub struct Resolver;

impl Resolver {
    pub fn new(_locale: &str) -> Option<Self> {
        None
    }
    pub fn family(&mut self, _family: &Family, _font: &CssFont) -> Option<Choice> {
        None
    }
    pub fn standard(&mut self, _font: &CssFont) -> Option<Choice> {
        None
    }
    pub fn last_resort(&mut self, _font: &CssFont) -> Option<Choice> {
        None
    }
    pub fn fallback(&mut self, _ch: char, _font: &CssFont) -> Option<Choice> {
        None
    }
}
