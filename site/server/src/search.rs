//! Search over the index that the site build writes (`search-index.json`): every term must occur
//! somewhere in an entry, and titles and headings weigh more than text.

use serde::Deserialize;

#[derive(Deserialize)]
struct Entry {
    url: String,
    title: String,
    section: String,
    headings: Vec<String>,
    text: String,
}

#[derive(Deserialize)]
struct File {
    entries: Vec<Entry>,
}

struct Prepared {
    entry: Entry,
    title: String,
    headings: String,
    text: String,
}

pub struct Index {
    entries: Vec<Prepared>,
}

pub struct Hit {
    pub url: String,
    pub title: String,
    pub section: String,
    pub excerpt: String,
}

/// ASCII case folding keeps byte offsets, so an excerpt can be cut from the original text.
fn fold(text: &str) -> String {
    text.to_ascii_lowercase()
}

pub fn terms(query: &str) -> Vec<String> {
    let mut found: Vec<String> = fold(query)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|term| !term.is_empty())
        .map(str::to_owned)
        .collect();
    found.dedup();
    found.truncate(8);
    found
}

impl Index {
    pub fn from_json(bytes: &[u8]) -> Result<Index, String> {
        let file: File = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        Ok(Index {
            entries: file
                .entries
                .into_iter()
                .map(|entry| Prepared {
                    title: fold(&entry.title),
                    headings: fold(&entry.headings.join(" ")),
                    text: fold(&entry.text),
                    entry,
                })
                .collect(),
        })
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let terms = terms(query);
        if terms.is_empty() {
            return Vec::new();
        }
        let mut scored: Vec<(u32, &Prepared)> = self
            .entries
            .iter()
            .filter_map(|prepared| {
                let mut score = 0u32;
                for term in &terms {
                    let in_title = prepared.title.contains(term.as_str());
                    let in_headings = prepared.headings.contains(term.as_str());
                    let occurrences = prepared.text.matches(term.as_str()).count() as u32;
                    if !in_title && !in_headings && occurrences == 0 {
                        return None;
                    }
                    if in_title {
                        score += 10;
                        if prepared
                            .title
                            .split(|c: char| !c.is_alphanumeric())
                            .any(|word| word == term)
                        {
                            score += 5;
                        }
                    }
                    if in_headings {
                        score += 4;
                    }
                    score += occurrences.min(5);
                }
                Some((score, prepared))
            })
            .collect();
        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.entry.title.cmp(&b.1.entry.title))
        });
        scored
            .into_iter()
            .take(limit)
            .map(|(_, prepared)| Hit {
                url: prepared.entry.url.clone(),
                title: prepared.entry.title.clone(),
                section: prepared.entry.section.clone(),
                excerpt: excerpt(&prepared.entry.text, &prepared.text, &terms),
            })
            .collect()
    }
}

fn excerpt(text: &str, folded: &str, terms: &[String]) -> String {
    let at = terms
        .iter()
        .filter_map(|term| folded.find(term.as_str()))
        .min()
        .unwrap_or(0);
    let mut start = at.saturating_sub(60);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    let mut end = (start + 200).min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.push_str(text[start..end].trim());
    if end < text.len() {
        out.push('…');
    }
    out
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The results list that is placed under the search form.
pub fn results_html(query: &str, hits: &[Hit]) -> String {
    let mut html = format!(
        "<section class=\"results\" aria-label=\"Search results\"><p>{} for <strong>{}</strong></p>",
        match hits.len() {
            0 => "No results".to_owned(),
            1 => "1 result".to_owned(),
            n => format!("{n} results"),
        },
        escape(query)
    );
    if !hits.is_empty() {
        html.push_str("<ol>");
        for hit in hits {
            html.push_str(&format!(
                "<li><a href=\"{}\">{}</a> <span class=\"section\">{}</span><p>{}</p></li>",
                escape(&hit.url),
                escape(&hit.title),
                escape(&hit.section),
                escape(&hit.excerpt)
            ));
        }
        html.push_str("</ol>");
    }
    html.push_str("</section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> Index {
        Index::from_json(
            br#"{"release":"1","entries":[
              {"url":"/a/","title":"Rava.List: reverse","section":"Library","headings":[],"text":"Reverse a list. Return elements in reverse order."},
              {"url":"/b/","title":"Lists guide","section":"Docs","headings":["Reversing"],"text":"A guide to lists, including how to reverse them and more words here."},
              {"url":"/c/","title":"Install","section":"Site","headings":["Downloads"],"text":"Download the release archive."}
            ]}"#,
        )
        .unwrap()
    }

    #[test]
    fn terms_are_lowercase_words_and_bounded() {
        assert_eq!(terms("Rava.List  REVERSE!"), ["rava", "list", "reverse"]);
        assert_eq!(terms("a a b"), ["a", "b"]);
        assert_eq!(terms("").len(), 0);
        assert_eq!(terms("1 2 3 4 5 6 7 8 9 10").len(), 8);
    }

    #[test]
    fn every_term_must_occur_and_titles_rank_first() {
        let index = index();
        let hits = index.search("reverse list", 10);
        assert_eq!(
            hits.iter().map(|hit| hit.url.as_str()).collect::<Vec<_>>(),
            ["/a/", "/b/"]
        );
        assert!(index.search("reverse download", 10).is_empty());
        assert_eq!(index.search("download", 10)[0].url, "/c/");
        assert!(index.search("", 10).is_empty());
    }

    #[test]
    fn an_excerpt_is_cut_around_the_first_match_on_character_boundaries() {
        let text = format!("{}needle{}", "é".repeat(100), "ü".repeat(200));
        let folded = text.to_ascii_lowercase();
        let out = excerpt(&text, &folded, &["needle".to_owned()]);
        assert!(out.contains("needle"));
        assert!(out.starts_with('…') && out.ends_with('…'));
    }

    #[test]
    fn results_are_escaped() {
        let hits = vec![Hit {
            url: "/x/?a=1&b=2".into(),
            title: "<b>t</b>".into(),
            section: "S".into(),
            excerpt: "e\"x".into(),
        }];
        let html = results_html("<script>", &hits);
        assert!(!html.contains("<script>") && !html.contains("<b>"));
        assert!(html.contains("&lt;script&gt;") && html.contains("a=1&amp;b=2"));
        assert!(results_html("zz", &[]).contains("No results"));
    }
}
