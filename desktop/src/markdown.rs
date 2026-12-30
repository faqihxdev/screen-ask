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

/// The first words as plain text, for a notification.
pub fn preview(body: &str) -> String {
    const LENGTH: usize = 300;
    let mut text = String::new();
    for event in Parser::new_ext(body, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH) {
        match event {
            Event::Text(s) | Event::Code(s) | Event::Html(s) | Event::InlineHtml(s) => {
                text.push_str(&s);
            }
            Event::SoftBreak | Event::HardBreak | Event::Rule | Event::End(_)
                if !text.ends_with(' ') && !matches!(event, Event::End(tag) if inline(tag)) =>
            {
                text.push(' ');
            }
            _ => (),
        }
        if text.len() > LENGTH {
            break;
        }
    }
    let text: Vec<_> = text.split_whitespace().collect();
    text.join(" ").chars().take(LENGTH).collect()
}

fn inline(tag: TagEnd) -> bool {
    matches!(
        tag,
        TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough | TagEnd::Link | TagEnd::Image
    )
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

    #[test]
    fn previews_read_as_plain_text() {
        let body = "## Arrival\n\n**90** minutes, [see](https://example.com) `plan`.\n\n|a|b|\n|-|-|\n|1|2|";
        assert_eq!(preview(body), "Arrival 90 minutes, see plan. a b 1 2");
    }
}
