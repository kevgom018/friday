//! What to consult for a task, such as before a quiz: pages about the theory, and pages to
//! practice with (docs/decisions/0035-milestones-and-material.md). A model may pick among pages
//! that a search found, by their number. It can't add an address of its own.

use anyhow::{Result, bail};

use super::Task;
use crate::shared::{Timestamp, Title, named_enum};
use crate::web::{SearchResult, WebAddress};

/// More than this is a reading list.
pub const MOST_PAGES: usize = 4;
const LONGEST_REASON: usize = 160;

named_enum!(MaterialKind {
    Theory = "theory",
    Practice = "practice",
});

/// One page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Material {
    pub kind: MaterialKind,
    pub title: Title,
    pub address: WebAddress,
    /// What it's good for.
    pub why: Option<String>,
}

/// A page that a model chose: its place among the results, from 1.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pick {
    pub number: usize,
    pub why: String,
}

impl Material {
    /// The pages that were picked. Numbers that nothing has are ignored, and without any that
    /// make sense, it's the first pages that the search found.
    pub fn pick(kind: MaterialKind, found: &[SearchResult], picks: &[Pick]) -> Vec<Self> {
        let page = |number: usize, why: &str| {
            let result = found.get(number.checked_sub(1)?)?;
            let host = result.address.url().host_str().unwrap_or_default();
            Some(Self {
                kind,
                title: Title::one_line(&result.title).or_else(|| Title::one_line(host))?,
                address: result.address.clone(),
                why: Title::one_line(why).map(|why| why.as_str().chars().take(LONGEST_REASON).collect()),
            })
        };
        let mut pages: Vec<Self> = Vec::new();
        for pick in picks {
            pages.extend(page(pick.number, &pick.why).filter(|new| pages.iter().all(|it| it.address != new.address)));
        }
        if pages.is_empty() {
            pages = (1..=MOST_PAGES).filter_map(|number| page(number, "")).collect();
        }
        pages.truncate(MOST_PAGES);
        pages
    }
}

impl Task {
    /// Keeps these pages instead of the ones of the same kinds.
    pub fn recommend(&mut self, pages: Vec<Material>, now: Timestamp) {
        let state = &mut self.state;
        state
            .material
            .retain(|old| pages.iter().all(|new| new.kind != old.kind));
        state.material.extend(pages);
        state.material.sort_by_key(|page| page.kind == MaterialKind::Practice);
        state.updated_at = now;
    }

    /// Takes a page off the list.
    pub fn drop_material(&mut self, address: &WebAddress, now: Timestamp) -> Result<()> {
        let before = self.state.material.len();
        self.state.material.retain(|page| page.address != *address);
        if self.state.material.len() == before {
            bail!("this task doesn't have the page {address}");
        }
        self.state.updated_at = now;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::TaskChanges;

    fn found(count: usize) -> Vec<SearchResult> {
        let result = |number: usize| SearchResult {
            title: format!("Page\n{number}"),
            address: WebAddress::parse(&format!("https://site.example/{number}")).unwrap(),
            excerpt: String::new(),
            published: None,
        };
        (1..=count).map(result).collect()
    }

    fn pick(number: usize) -> Pick {
        Pick {
            number,
            why: "solved\nexercises".into(),
        }
    }

    #[test]
    fn only_pages_that_the_search_found_can_be_picked() {
        let picks = [pick(3), pick(0), pick(99), pick(3), pick(1)];
        let pages = Material::pick(MaterialKind::Practice, &found(5), &picks);
        let said: Vec<_> = pages.iter().map(|page| page.address.as_str()).collect();
        assert_eq!(said, ["https://site.example/3", "https://site.example/1"]);
        assert_eq!(pages[0].title.as_str(), "Page 3");
        assert_eq!(pages[0].why.as_deref(), Some("solved exercises"));

        let first = Material::pick(MaterialKind::Theory, &found(9), &[pick(42)]);
        assert_eq!((first.len(), first[0].why.clone()), (MOST_PAGES, None));
        assert!(Material::pick(MaterialKind::Theory, &[], &[pick(1)]).is_empty());
    }

    #[test]
    fn new_pages_replace_only_those_of_their_kind() {
        let now = Timestamp::parse("2027-01-11T12:00:00Z").unwrap();
        let changes = TaskChanges {
            title: Title::one_line("Quiz 2"),
            ..Default::default()
        };
        let mut task = Task::create(changes, now).unwrap();
        task.recommend(Material::pick(MaterialKind::Practice, &found(2), &[]), now);
        task.recommend(Material::pick(MaterialKind::Theory, &found(1), &[]), now);
        task.recommend(Material::pick(MaterialKind::Practice, &found(3), &[pick(3)]), now);
        let kinds: Vec<_> = task.material.iter().map(|page| page.kind).collect();
        assert_eq!(kinds, [MaterialKind::Theory, MaterialKind::Practice]);
        let page = task.material[1].address.clone();
        task.drop_material(&page, now).unwrap();
        assert!(task.drop_material(&page, now).is_err());
        assert_eq!(task.material.len(), 1);
    }
}
