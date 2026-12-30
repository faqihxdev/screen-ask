use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
use url::Url;

pub fn web_url(raw: &str) -> Option<String> {
    let u = Url::parse(raw).ok()?;
    (matches!(u.scheme(), "http" | "https")
        && u.has_host()
        && u.username().is_empty()
        && u.password().is_none())
    .then(|| u.into())
}

pub fn render(body: &str) -> String {
    let mut output = String::with_capacity(body.len());
    let mut link = false;
    // Never fetch images or pass model-supplied HTML through to a privileged webview.
    let events = Parser::new_ext(body, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH)
        .filter_map(|event| match event {
            Event::Html(s) | Event::InlineHtml(s) => Some(Event::Text(s)),
            Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => None,
            Event::Start(Tag::Link { ref dest_url, .. }) => {
                link = web_url(dest_url).is_some();
                link.then_some(event)
            }
            Event::End(TagEnd::Link) => link.then_some(event),
            _ => Some(event),
        });
    html::push_html(&mut output, events);
    output
}

/// Keeps the line breaks of text that is not Markdown.
pub fn plain(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let lines = text.lines().enumerate().flat_map(|(n, line)| {
        let line = Event::Text(line.into());
        (n > 0)
            .then_some(Event::HardBreak)
            .into_iter()
            .chain([line])
    });
    html::push_html(&mut output, lines);
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safe_markdown() {
        let out = render(
            "# Title\n\n**Yes** [source](https://example.com)\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```rs\nlet x = 1;\n```",
        );
        for tag in [
            "<h1>",
            "<strong>Yes",
            "<a href=\"https://example.com\"",
            "<table>",
            "<pre><code",
        ] {
            assert!(out.contains(tag), "{out}")
        }
        let out = render(
            "<script>alert('x')</script>\n\n![img](https://example.org/pixel) [link](javascript:evil) [bad](file:///test) <img src=x onerror=evil>",
        );
        for tag in ["<script", "<img", "href=", "example.org"] {
            assert!(!out.contains(tag), "{out}")
        }
        assert!(web_url("https://good@evil.test").is_none());
    }
}
