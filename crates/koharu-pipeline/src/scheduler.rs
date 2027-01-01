use std::collections::{BTreeMap, BTreeSet};

use koharu_scene::EntityId;

use crate::Stage;

#[derive(Clone, Copy, Eq, PartialEq)]
enum WorkState {
    Pending,
    Running,
    Finished,
}

struct StageWork {
    stage: Stage,
    state: WorkState,
}

struct PageWork {
    page: EntityId,
    stages: Vec<StageWork>,
}

impl PageWork {
    fn started(&self) -> bool {
        self.stages
            .iter()
            .any(|work| work.state != WorkState::Pending)
    }

    fn finished(&self) -> bool {
        self.stages
            .iter()
            .all(|work| work.state == WorkState::Finished)
    }

    /// Whether nothing but translation is left of the page's work.
    /// A translation server may take any time to answer, so such a page holds
    /// no place in the window and the other stages run on to the last page.
    fn awaits_only_translation(&self) -> bool {
        self.stages
            .iter()
            .all(|work| work.stage == Stage::Translation || work.state == WorkState::Finished)
    }

    fn ready(&self, index: usize) -> bool {
        let Some(prerequisite) = prerequisite(self.stages[index].stage) else {
            return true;
        };
        self.stages
            .iter()
            .find(|work| work.stage == prerequisite)
            .is_none_or(|work| work.state == WorkState::Finished)
    }
}

pub(crate) struct Scheduler {
    pages: Vec<PageWork>,
    page_index: BTreeMap<EntityId, usize>,
    page_window: usize,
    active_pages: usize,
    head: usize,
    total: usize,
}

impl Scheduler {
    pub(crate) fn new(pages: &[EntityId], stages: &[Stage]) -> Self {
        let pages = pages
            .iter()
            .map(|page| PageWork {
                page: *page,
                stages: stages
                    .iter()
                    .map(|stage| StageWork {
                        stage: *stage,
                        state: WorkState::Pending,
                    })
                    .collect(),
            })
            .collect::<Vec<_>>();
        let total = pages.len().saturating_mul(stages.len());
        Self {
            page_index: pages
                .iter()
                .enumerate()
                .map(|(index, page)| (page.page, index))
                .collect(),
            pages,
            page_window: stages.len().max(1),
            active_pages: 0,
            head: 0,
            total,
        }
    }

    pub(crate) fn total(&self) -> usize {
        self.total
    }

    pub(crate) fn start_next(
        &mut self,
        busy_stages: &BTreeSet<Stage>,
    ) -> Option<(EntityId, Stage)> {
        for page_index in self.head..self.pages.len() {
            let started = self.pages[page_index].started();
            if !started && self.active_pages >= self.page_window {
                break;
            }
            let stage_index =
                self.pages[page_index]
                    .stages
                    .iter()
                    .enumerate()
                    .find_map(|(index, work)| {
                        (work.state == WorkState::Pending
                            && !busy_stages.contains(&work.stage)
                            && self.pages[page_index].ready(index))
                        .then_some(index)
                    });
            let Some(stage_index) = stage_index else {
                continue;
            };
            if !started && !self.pages[page_index].awaits_only_translation() {
                self.active_pages += 1;
            }
            let page = &mut self.pages[page_index];
            let work = &mut page.stages[stage_index];
            work.state = WorkState::Running;
            return Some((page.page, work.stage));
        }
        None
    }

    /// Puts a running stage back, to be started again.
    pub(crate) fn requeue(&mut self, page: EntityId, stage: Stage) {
        let Some(&page_index) = self.page_index.get(&page) else {
            return;
        };
        let page = &mut self.pages[page_index];
        let held_window = !page.awaits_only_translation();
        if let Some(work) = page.stages.iter_mut().find(|work| work.stage == stage) {
            work.state = WorkState::Pending;
        }
        // A page with nothing started is counted into the window again when it is.
        if held_window && !page.started() {
            self.active_pages = self.active_pages.saturating_sub(1);
        }
    }

    /// Finishes everything left of a page, and returns the stages that were left.
    pub(crate) fn drop_page(&mut self, page: EntityId) -> Vec<Stage> {
        let Some(&page_index) = self.page_index.get(&page) else {
            return Vec::new();
        };
        let page = &mut self.pages[page_index];
        let held_window = page.started() && !page.awaits_only_translation();
        let left = page
            .stages
            .iter_mut()
            .filter(|work| work.state != WorkState::Finished)
            .map(|work| {
                work.state = WorkState::Finished;
                work.stage
            })
            .collect();
        if held_window {
            self.active_pages = self.active_pages.saturating_sub(1);
        }
        while self.head < self.pages.len() && self.pages[self.head].finished() {
            self.head += 1;
        }
        left
    }

    /// Returns whether the page has just left the window: nothing but
    /// translation is left of it, if anything.
    pub(crate) fn complete_stage(&mut self, page: EntityId, stage: Stage) -> bool {
        let Some(&page_index) = self.page_index.get(&page) else {
            return false;
        };
        let page = &mut self.pages[page_index];
        let held_window = !page.awaits_only_translation();
        if let Some(work) = page.stages.iter_mut().find(|work| work.stage == stage) {
            work.state = WorkState::Finished;
        }
        let left_window = held_window && page.awaits_only_translation();
        if left_window {
            self.active_pages = self.active_pages.saturating_sub(1);
        }
        while self.head < self.pages.len() && self.pages[self.head].finished() {
            self.head += 1;
        }
        left_window
    }
}

const fn prerequisite(stage: Stage) -> Option<Stage> {
    match stage {
        Stage::Detection => None,
        Stage::Ocr | Stage::Inpainting => Some(Stage::Detection),
        Stage::Translation => Some(Stage::Ocr),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages(count: usize) -> Vec<EntityId> {
        (0..count).map(|_| EntityId::new()).collect()
    }

    #[test]
    fn rerun_and_dropped_pages_give_back_their_place_in_the_window() {
        let pages = pages(3);
        let mut scheduler = Scheduler::new(&pages, &[Stage::Detection]);
        let busy = BTreeSet::new();

        // Put back more often than the window holds pages: it must not fill up.
        for _ in 0..4 {
            assert_eq!(
                scheduler.start_next(&busy),
                Some((pages[0], Stage::Detection))
            );
            scheduler.requeue(pages[0], Stage::Detection);
        }
        assert_eq!(
            scheduler.start_next(&busy),
            Some((pages[0], Stage::Detection))
        );
        assert_eq!(scheduler.drop_page(pages[0]), [Stage::Detection]);
        assert_eq!(scheduler.drop_page(pages[1]), [Stage::Detection]);
        assert!(scheduler.drop_page(pages[1]).is_empty());
        assert_eq!(
            scheduler.start_next(&busy),
            Some((pages[2], Stage::Detection))
        );
    }

    #[test]
    fn starts_pages_in_order_and_models_independently() {
        let pages = pages(2);
        let mut scheduler = Scheduler::new(&pages, &Stage::ALL);
        let mut busy = BTreeSet::new();

        let first = scheduler.start_next(&busy).unwrap();
        assert_eq!(first, (pages[0], Stage::Detection));
        busy.insert(Stage::Detection);
        assert!(scheduler.start_next(&busy).is_none());

        busy.clear();
        assert!(!scheduler.complete_stage(pages[0], Stage::Detection));
        let ocr = scheduler.start_next(&busy).unwrap();
        busy.insert(ocr.1);
        let inpainting = scheduler.start_next(&busy).unwrap();
        busy.insert(inpainting.1);
        let next_page = scheduler.start_next(&busy).unwrap();
        busy.insert(next_page.1);
        assert_eq!(ocr, (pages[0], Stage::Ocr));
        assert_eq!(inpainting, (pages[0], Stage::Inpainting));
        assert_eq!(next_page, (pages[1], Stage::Detection));

        assert!(!scheduler.complete_stage(pages[0], Stage::Ocr));
        busy.remove(&Stage::Ocr);
        let translation = scheduler.start_next(&busy).unwrap();
        assert_eq!(translation, (pages[0], Stage::Translation));
        assert!(busy.contains(&Stage::Detection));
        assert!(busy.contains(&Stage::Inpainting));
    }

    #[test]
    fn a_hung_translation_does_not_hold_back_the_other_stages() {
        let pages = pages(10);
        let mut scheduler = Scheduler::new(&pages, &Stage::ALL);
        let mut busy = BTreeSet::new();
        let mut finished = 0;

        // Translation starts once and never answers.
        while let Some((page, stage)) = scheduler.start_next(&busy) {
            if stage == Stage::Translation {
                busy.insert(stage);
                continue;
            }
            scheduler.complete_stage(page, stage);
            finished += 1;
        }

        assert_eq!(finished, pages.len() * 3);
    }

    #[test]
    fn sliding_window_backpressures_fast_upstream_models() {
        let pages = pages(4);
        let stages = [Stage::Detection, Stage::Ocr, Stage::Inpainting];
        let mut scheduler = Scheduler::new(&pages, &stages);
        let mut busy = BTreeSet::new();

        assert_eq!(
            scheduler.start_next(&busy),
            Some((pages[0], Stage::Detection))
        );
        assert!(!scheduler.complete_stage(pages[0], Stage::Detection));
        let ocr = scheduler.start_next(&busy).unwrap();
        busy.insert(ocr.1);
        let inpainting = scheduler.start_next(&busy).unwrap();
        busy.insert(inpainting.1);

        for page in &pages[1..3] {
            assert_eq!(scheduler.start_next(&busy), Some((*page, Stage::Detection)));
            assert!(!scheduler.complete_stage(*page, Stage::Detection));
        }
        assert!(scheduler.start_next(&busy).is_none());

        assert!(!scheduler.complete_stage(pages[0], Stage::Ocr));
        assert!(scheduler.complete_stage(pages[0], Stage::Inpainting));
        busy.clear();
        assert_eq!(scheduler.start_next(&busy), Some((pages[1], Stage::Ocr)));
    }
}
