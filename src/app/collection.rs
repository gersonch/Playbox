use super::*;
use std::collections::HashMap;

// Keep each store's own metadata. The grouping is for navigation only.
#[derive(Clone, Copy)]
enum Slot {
    Saved(usize),
    Catalog(usize),
}

#[derive(Default)]
pub(super) struct Index {
    rows: HashMap<Option<Store>, Vec<(usize, Slot)>>,
}

impl Slot {
    fn game(self, app: &App) -> &Game {
        match self {
            Self::Saved(i) => &app.games[i],
            Self::Catalog(i) => &app.collection[i],
        }
    }
}

pub struct Title {
    variants: Vec<(Store, Slot)>,
}

impl Title {
    pub fn multiple(&self) -> bool {
        self.variants.len() > 1
    }
    pub fn label(&self) -> String {
        match self.variants.as_slice() {
            [(store, _)] => store.name().into(),
            [(a, _), (b, _)] => format!("{} · {}", a.name(), b.name()),
            list => format!("{} clientes", list.len()),
        }
    }
    fn slot(&self, filter: Option<Store>) -> Option<Slot> {
        self.variants
            .iter()
            .find(|(store, _)| filter.is_none_or(|s| s == *store))
            .map(|(_, slot)| *slot)
    }
}

// Preserve numbers, editions and test branches. Only fold equivalent wording.
fn title_key(name: &str) -> String {
    let lower = name.to_lowercase();
    let normalized = lower
        .replace("game of the year edition", "goty edition")
        .replace("the complete edition", "complete edition");
    let key: String = normalized.chars().filter(|c| c.is_alphanumeric()).collect();
    if key.is_empty() { lower } else { key }
}

impl App {
    pub(super) fn rebuild_collection(&mut self) {
        let mut groups: Vec<Title> = vec![];
        let mut by_name: HashMap<String, usize> = HashMap::new();
        let mut seen = HashSet::new();
        let counted = self
            .games
            .iter()
            .filter(|g| g.hidden || !self.unavailable_sources.contains(&g.source));
        let saved_sources: HashSet<_> = counted.clone().map(|g| &g.source).collect();
        let ea_titles: HashSet<_> = counted
            .filter(|g| g.source.store == Some(Store::Ea))
            .map(|g| crate::clients::title_key(&g.name))
            .collect();
        let saved = self
            .games
            .iter()
            .enumerate()
            .filter(|(_, g)| self.unavailable_sources.contains(&g.source))
            .map(|(i, _)| Slot::Saved(i));
        for slot in saved.chain((0..self.collection.len()).map(Slot::Catalog)) {
            let game = slot.game(self);
            let Some(store) = game.source.store else {
                continue;
            };
            if self.installed_sources.contains(&game.source)
                || saved_sources.contains(&game.source)
                || ((store == Store::Ea && game.source.product_id.starts_with("library:"))
                    && ea_titles.contains(&crate::clients::title_key(&game.name)))
                || !seen.insert(&game.source)
            {
                continue;
            }
            let key = title_key(&game.name);
            if let Some(&i) = by_name.get(&key)
                && !groups[i].variants.iter().any(|(s, _)| *s == store)
            {
                groups[i].variants.push((store, slot));
            } else {
                by_name.entry(key).or_insert(groups.len());
                groups.push(Title {
                    variants: vec![(store, slot)],
                });
            }
        }
        for title in &mut groups {
            if title.multiple() {
                title
                    .variants
                    .sort_by_key(|(store, _)| Store::ALL.iter().position(|s| s == store));
            }
        }
        groups.sort_by_cached_key(|title| title.variants[0].1.game(self).name.to_lowercase());
        let mut index = Index::default();
        for (i, title) in groups.iter().enumerate() {
            index
                .rows
                .entry(None)
                .or_default()
                .push((i, title.variants[0].1));
            for &(store, slot) in &title.variants {
                index.rows.entry(Some(store)).or_default().push((i, slot));
            }
        }
        self.titles = groups;
        self.collection_index = index;
        // A background refresh can change the game behind an open picker.
        if let Some(i) = self
            .layers
            .iter()
            .position(|l| matches!(l.page, Page::ChooseClient | Page::ConfirmInstall(_)))
        {
            self.layers.truncate(i);
            self.hits.clear();
        }
    }

    pub fn collection_store(&self) -> Option<Store> {
        self.collection_layer().and_then(|(filter, _)| filter)
    }

    fn collection_layer(&self) -> Option<(Option<Store>, usize)> {
        self.layers.iter().rev().find_map(|layer| match layer.page {
            Page::Collection(filter) => Some((filter, layer.focus)),
            _ => None,
        })
    }

    pub fn collection_rows(
        &self,
        filter: Option<Store>,
    ) -> impl ExactSizeIterator<Item = (&Game, &Title)> + DoubleEndedIterator {
        self.collection_index
            .rows
            .get(&filter)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|&(i, slot)| (slot.game(self), &self.titles[i]))
    }

    pub(super) fn cards_for_store(&self, filter: Option<Store>) -> Vec<&Game> {
        self.collection_rows(filter).map(|(game, _)| game).collect()
    }

    #[cfg(test)]
    pub(super) fn collection_cards(&self) -> Vec<&Game> {
        self.cards_for_store(self.collection_store())
    }

    fn selected_title(&self) -> Option<(&Game, &Title)> {
        let (filter, i) = self.collection_layer()?;
        self.collection_rows(filter).nth(i)
    }

    pub(super) fn client_title(&self) -> String {
        self.selected_title()
            .map(|(game, _)| game.name.clone())
            .unwrap_or_default()
    }
    pub(super) fn installation_game(&self, store: Store) -> Option<Game> {
        let (_, title) = self.selected_title()?;
        Some(title.slot(Some(store))?.game(self).clone())
    }

    pub(super) fn client_choices(&self) -> Vec<Choice> {
        let Some((_, title)) = self.selected_title() else {
            return vec![];
        };
        title
            .variants
            .iter()
            .map(|&(store, _)| {
                Choice::new(
                    store.name(),
                    if self.collection_store() == Some(store) {
                        "Filtro actual"
                    } else {
                        ""
                    },
                    Action::PrepareInstall(store),
                )
            })
            .collect()
    }

    pub(super) fn filter_choices(&self) -> Vec<Choice> {
        let current = self.collection_store();
        std::iter::once(None)
            .chain(Store::ALL.into_iter().map(Some))
            .map(|filter| {
                let count = self.collection_rows(filter).count();
                let label = if count == 1 {
                    "1 juego".into()
                } else {
                    format!("{count} juegos")
                };
                Choice::new(
                    filter.map_or("Todos los clientes", Store::name),
                    if filter == current {
                        format!("Activo · {label}")
                    } else {
                        label
                    },
                    Action::FilterCollection(filter),
                )
            })
            .collect()
    }

    pub(super) fn open_client_filter(&mut self) {
        let Some((filter, _)) = self.collection_layer() else {
            return;
        };
        self.status.clear();
        self.hits.clear();
        self.push(Page::FilterClients);
        self.layers.last_mut().unwrap().focus = Store::ALL
            .iter()
            .position(|s| Some(*s) == filter)
            .map_or(0, |i| i + 1);
    }

    pub(super) fn filter_collection(&mut self, next: Option<Store>) {
        self.pop();
        let focus = self
            .selected_title()
            .and_then(|(_, selected)| {
                self.collection_rows(next)
                    .position(|(_, title)| std::ptr::eq(selected, title))
            })
            .unwrap_or(0);
        if let Some(layer) = self.layers.last_mut() {
            layer.page = Page::Collection(next);
            layer.focus = focus;
        }
        self.hits.clear();
    }

    pub(super) fn open_collection(&mut self) {
        self.status.clear();
        self.collection_focused = true;
        self.hits.clear();
        self.push(Page::Collection(None));
    }

    pub(super) fn collection_input(&mut self, input: Input, focus: usize) {
        let columns = self.collection_columns as isize;
        let delta = match input {
            Input::Left => -1,
            Input::Right => 1,
            Input::Up => -columns,
            Input::Down => columns,
            Input::PreviousTab => -2 * columns,
            Input::NextTab => 2 * columns,
            Input::Accept => {
                if self.installation.is_some() {
                    self.open_install_progress();
                    return;
                }
                let Some((_, title)) = self.selected_title() else {
                    return;
                };
                if title.multiple() {
                    let index = title
                        .variants
                        .iter()
                        .position(|(s, _)| Some(*s) == self.collection_store())
                        .unwrap_or(0);
                    self.hits.clear();
                    self.status.clear();
                    self.push(Page::ChooseClient);
                    self.layers.last_mut().unwrap().focus = index;
                } else {
                    self.action(Action::PrepareInstall(title.variants[0].0));
                }
                return;
            }
            Input::Favorite => {
                self.open_client_filter();
                return;
            }
            Input::Details => {
                self.action(Action::CollectionStores);
                return;
            }
            Input::Back => {
                self.status.clear();
                self.pop();
                return;
            }
            _ => return,
        };
        let limit = self
            .collection_rows(self.collection_store())
            .count()
            .saturating_sub(1);
        if let Some(layer) = self.layers.last_mut() {
            layer.focus = focus.min(limit).saturating_add_signed(delta).min(limit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> App {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let item = |id: &str, name: &str| Game {
            source: id.into(),
            name: name.into(),
            ..Game::default()
        };
        db.save_collection(
            &[
                item("22", "A Plague Tale: Innocence"),
                item("epic:a", "A Plague Tale Innocence™"),
                item("gog:5", "Only GOG"),
                item("23", "Metro Redux"),
            ],
            None,
        )
        .unwrap();
        let mut app = App::new(std::ptr::null_mut(), db, None).unwrap();
        app.open_collection();
        app
    }
    fn press(app: &mut App, keys: &[u16]) {
        for key in keys {
            app.controller_input(*key, None, true)
        }
    }
    #[test]
    fn duplicate_prompts_with_only_its_clients_and_back_preserves_focus() {
        let mut app = fixture();
        assert_eq!(
            app.collection_cards().len(),
            3 + stores::riot_catalog().len()
        );
        assert_eq!(
            app.selected_title().unwrap().1.label(),
            "Steam · Epic Games"
        );
        press(&mut app, &[XINPUT_GAMEPAD_A]);
        assert!(app.layers.last().unwrap().page == Page::ChooseClient);
        assert!(matches!(
            app.choices().as_slice(),
            [
                Choice(_, _, Action::PrepareInstall(Store::Steam)),
                Choice(_, _, Action::PrepareInstall(Store::Epic))
            ]
        ));
        press(&mut app, &[XINPUT_GAMEPAD_DPAD_DOWN, XINPUT_GAMEPAD_B]);
        assert_eq!(app.collection_layer(), Some((None, 0)));
        assert!(app.pc.browsing.is_none());
        assert_eq!(app.db.store_collection().unwrap().len(), 4);
    }
    #[test]
    fn confirm_tracks_selected_variant_and_back_never_starts_install() {
        let mut app = fixture();
        press(
            &mut app,
            &[XINPUT_GAMEPAD_A, XINPUT_GAMEPAD_DPAD_DOWN, XINPUT_GAMEPAD_A],
        );
        assert!(app.layers.last().unwrap().page == Page::ConfirmInstall(Store::Epic));
        assert_eq!(
            app.installation_game(Store::Epic)
                .unwrap()
                .source
                .legacy_key(),
            "epic:a"
        );
        assert!(matches!(
            app.choices()[0].2,
            Action::BeginInstall(Store::Epic)
        ));
        press(&mut app, &[XINPUT_GAMEPAD_B, XINPUT_GAMEPAD_B]);
        assert!(app.installation.is_none());
        assert_eq!(app.collection_layer(), Some((None, 0)));
        assert!(app.games.is_empty());
    }

    #[test]
    fn controller_filters_and_preselects_the_filtered_store() {
        let mut app = fixture();
        press(&mut app, &[XINPUT_GAMEPAD_Y]);
        assert!(app.layers.last().unwrap().page == Page::FilterClients);
        assert_eq!(app.choices().len(), Store::ALL.len() + 1);
        let i = app
            .choices()
            .iter()
            .position(|c| matches!(c.2, Action::FilterCollection(Some(Store::Epic))))
            .unwrap();
        for _ in 0..i {
            app.input(Input::Down);
        }
        app.input(Input::Accept);
        assert_eq!(app.collection_store(), Some(Store::Epic));
        assert_eq!(app.collection_cards().len(), 1);
        assert_eq!(app.collection_cards()[0].source.legacy_key(), "epic:a");
        app.input(Input::Accept);
        let focus = app.layers.last().unwrap().focus;
        assert!(matches!(
            app.choices()[focus].2,
            Action::PrepareInstall(Store::Epic)
        ));
        app.input(Input::Back);
        app.input(Input::Favorite);
        assert_eq!(app.layers.last().unwrap().focus, i);
        for _ in 0..i {
            app.input(Input::Up);
        }
        app.input(Input::Accept);
        assert_eq!(app.collection_store(), None);
        assert_eq!(app.selected_title().unwrap().0.source.legacy_key(), "22");
    }
    #[test]
    fn filtering_empty_store_and_excluding_installed_copy() {
        let mut app = fixture();
        app.installed_sources.insert("22".into());
        app.rebuild_collection();
        let (game, title) = app.selected_title().unwrap();
        assert_eq!(game.source.legacy_key(), "epic:a");
        assert!(!title.multiple());
        app.open_client_filter();
        app.action(Action::FilterCollection(Some(Store::Ea)));
        assert!(app.collection_cards().is_empty());
        app.input(Input::Accept);
        assert_eq!(app.layers.len(), 1);
        app.open_client_filter();
        app.action(Action::FilterCollection(None));
        assert!(app.collection_cards().len() > 1);
    }
    #[test]
    fn editions_and_sequels_remain_distinct() {
        assert_ne!(title_key("Fallout 3"), title_key("Fallout 3 GOTY Edition"));
        assert_ne!(title_key("For Honor"), title_key("For Honor - Public Test"));
        assert_ne!(
            title_key("Fantasy General"),
            title_key("Fantasy General II")
        );
        assert_eq!(
            title_key("Game GOTY Edition"),
            title_key("Game: Game of the Year Edition")
        );
        assert_eq!(
            title_key("Nioh: Complete Edition"),
            title_key("NIOH®: The Complete Edition")
        );
    }
}
