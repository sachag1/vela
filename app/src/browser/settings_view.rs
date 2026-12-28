//! La page de réglages : un panneau par-dessus la page, dans la même matière
//! que la barre de commande.

use gpui::{
    div, point, prelude::*, px, rgb, rgba, size, AnyElement, Bounds, Context, ElementId, Pixels,
    SharedString, Size, Window,
};

use super::{horizon, update_waits_restart, Browser, ICONS};
use crate::{
    blocker,
    dev::t,
    engine::Cmd,
    import::{self, Source},
    keys::Command,
    settings::{self, th, ASSISTANTS, SEARCH_ENGINES},
    store, update,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Appearance,
    Search,
    Privacy,
    Extensions,
    Data,
    Links,
    Account,
    Devices,
    About,
}

const SECTIONS: [(Section, &str, &str, &str); 9] = [
    (Section::Appearance, "\u{E790}", "Apparence", "Appearance"),
    (Section::Search, "\u{E721}", "Recherche", "Search"),
    (Section::Privacy, "\u{EA18}", "Confidentialité", "Privacy"),
    (Section::Extensions, "\u{EA86}", "Extensions", "Extensions"),
    (Section::Data, "\u{E8B7}", "Données", "Data"),
    (Section::Links, "\u{E71B}", "Liens", "Links"),
    (Section::Account, "\u{E77B}", "Compte", "Account"),
    (Section::Devices, "\u{E7F4}", "Appareils", "Devices"),
    (Section::About, "\u{E946}", "À propos", "About"),
];

const REPOSITORY: &str = "https://github.com/sachag1/vela";

impl Browser {
    pub(super) fn panel_bounds(view: Size<Pixels>) -> Bounds<Pixels> {
        let width = 820f32.min(f32::from(view.width) * 0.92);
        let height = 560f32.min(f32::from(view.height) * 0.86);
        Bounds::new(
            point(
                px(((f32::from(view.width) - width) / 2.0).round()),
                px(((f32::from(view.height) - height) / 2.0).round()),
            ),
            size(px(width), px(height)),
        )
    }

    /// Une pastille. Numérotée, c'est un choix parmi plusieurs, allumé si c'est
    /// l'actuel ; sans numéro, une action, allumée si c'est la principale.
    pub(super) fn pill(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        selected: bool,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let id = id.into();
        let action = matches!(id, ElementId::Name(_));
        Self::pill_as(action, id, label, selected, cx, on)
    }

    /// Un choix ou une case, même sans numéro : jamais l'action principale.
    pub(super) fn choice(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        selected: bool,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        Self::pill_as(false, id, label, selected, cx, on)
    }

    fn pill_as(
        action: bool,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        selected: bool,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        div()
            .id(id)
            .h(px(30.))
            .px(px(13.))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(15.))
            .text_size(px(12.))
            .cursor_pointer()
            .when(selected && action, |pill| super::look::main(pill.text_color(rgb(th().text)), 0xffffff24, 0xffffff24))
            .when(selected && !action, |pill| super::look::chosen(pill, 0xffffff24).text_color(rgb(th().text)))
            .when(!selected, |pill| super::look::soft(pill, 0xffffff0a, 0xffffff17).text_color(rgb(th().dim)))
            .on_click(cx.listener(move |this, _, window, cx| {
                on(this, window, cx);
                cx.notify();
            }))
            .child(label.into())
            .into_any_element()
    }

    /// Une ligne de réglage : son nom, ce qu'il fait, et de quoi le changer.
    pub(super) fn setting(title: impl Into<SharedString>, detail: impl Into<SharedString>, controls: Vec<AnyElement>) -> AnyElement {
        let title = title.into();
        let controls = super::look::group(Self::controls(), title.clone(), true, controls);
        Self::setting_row(title, detail.into(), controls)
    }

    /// La même ligne, quand ses boutons ne sont pas un choix parmi plusieurs :
    /// des cases à cocher, ou un mélange.
    pub(super) fn setting_apart(title: impl Into<SharedString>, detail: impl Into<SharedString>, controls: Vec<AnyElement>) -> AnyElement {
        Self::setting_row(title.into(), detail.into(), Self::controls().children(controls))
    }

    /// Une ligne dont les choix prennent toute la largeur, sous le texte.
    fn setting_tall(title: &'static str, detail: &'static str, choices: gpui::Div) -> AnyElement {
        div()
            .py(px(14.))
            .flex()
            .flex_col()
            .gap(px(3.))
            .border_b_1()
            .border_color(rgba(th().stroke))
            .child(title)
            .child(div().text_size(px(12.)).text_color(rgb(th().dim)).child(detail))
            .child(choices.mt(px(9.)))
            .into_any_element()
    }

    fn controls() -> gpui::Div {
        // (la capsule prend un peu plus de place)
        let width = if th().night.is_some() { 372. } else { 350. };
        div().flex().flex_none().flex_wrap().justify_end().gap(px(6.)).max_w(px(width))
    }

    fn setting_row(title: SharedString, detail: SharedString, controls: gpui::Div) -> AnyElement {
        div()
            .py(px(14.))
            .flex()
            .items_center()
            .gap(px(20.))
            .border_b_1()
            .border_color(rgba(th().stroke))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(div().text_size(px(13.)).child(title))
                    .child(div().text_size(px(12.)).text_color(rgb(th().dim)).child(detail)),
            )
            .child(controls)
            .into_any_element()
    }

    pub(super) fn on_off(&self, id: &'static str, on: bool, cx: &mut Context<Self>, set: impl Fn(&mut Self, bool) + 'static + Copy) -> Vec<AnyElement> {
        vec![
            self.pill((id, 1usize), t("Activé", "On"), on, cx, move |this, _, _| set(this, true)),
            self.pill((id, 0usize), t("Désactivé", "Off"), !on, cx, move |this, _, _| set(this, false)),
        ]
    }

    pub(super) fn open_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.panel = None;
        self.open_ruled(url.to_string(), window, cx);
    }

    // ---------- actions ----------

    fn save_settings(&mut self) {
        self.settings.save();
    }

    /// Envoie au moteur le niveau de blocage voulu et les listes en plus.
    pub(super) fn configure_blocker(&self) {
        let maximal = self.settings.blocker_level >= 3;
        self.engine.send(Cmd::ConfigureBlocker {
            level: self.settings.blocker_level.clamp(2, 3),
            lists: if maximal {
                blocker::extra_lists(t("fr", "en") == "fr")
            } else {
                Vec::new()
            },
        });
    }

    /// Télécharge et installe (ou met à jour) le bloqueur de publicité.
    pub(super) fn install_blocker(&mut self, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        self.working = true;
        self.say(t("Téléchargement du bloqueur…", "Downloading the ad blocker…"));
        let installing = cx.background_spawn(async move { blocker::install() });
        cx.spawn(async move |this, cx| {
            let result = installing.await;
            let _ = this.update(cx, |this, cx| {
                this.working = false;
                match result {
                    Ok(version) => {
                        this.engine.send(Cmd::SyncExtensions);
                        this.configure_blocker();
                        this.say(format!("{} ({version})", t("Bloqueur installé", "Ad blocker installed")));
                    }
                    Err(error) => this.say(format!("{} : {error}", t("Installation impossible", "Install failed"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reprend d'un autre navigateur ce qu'on sait en lire.
    pub(super) fn import_from(&mut self, source: Source, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        if source == Source::Arc {
            return self.import_arc(None, cx);
        }
        self.working = true;
        self.say(format!("{} {}…", t("Import depuis", "Importing from"), source.name()));
        let reading = cx.background_spawn(async move { import::run(source) });
        cx.spawn(async move |this, cx| {
            let result = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.working = false;
                match result {
                    Ok(imported) => this.merge_import(imported, cx),
                    Err(error) => this.say(format!("{} : {error}", t("Import impossible", "Import failed"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn check_update(&mut self, cx: &mut Context<Self>) {
        if update::installed() {
            self.say(update_waits_restart());
            cx.notify();
            return;
        }
        self.say(t("Recherche d'une mise à jour…", "Checking for updates…"));
        let checking = cx.background_spawn(async move { update::check() });
        cx.spawn(async move |this, cx| {
            let found = checking.await;
            let _ = this.update(cx, |this, cx| {
                // (posée pendant la recherche : il n'y a plus qu'à rouvrir)
                if update::installed() {
                    this.say(update_waits_restart());
                    cx.notify();
                    return;
                }
                match &found {
                    Ok(Some(release)) => this.say(format!("{} {}", t("Nouvelle version :", "New version:"), release.version)),
                    Ok(None) => this.say(t("Vela est à jour", "Vela is up to date")),
                    Err(_) => this.say(t(
                        "Vérification impossible pour l'instant, réessayez plus tard",
                        "Could not check for updates right now, try again later",
                    )),
                }
                // (une recherche qui échoue n'efface pas une version déjà trouvée)
                if let Ok(found) = found {
                    this.update = found;
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---------- contenu ----------

    fn section_rows(&self, section: Section, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match section {
            Section::Appearance => {
                let matched = self.settings.matched();
                let mut themes = vec![self.pill(("theme", 0usize), t("Assorties au fond", "Matches the background"), matched, cx, |this, _, _| {
                    this.settings.choose_theme(None);
                    this.save_settings();
                })];
                themes.extend(settings::plain_themes().iter().enumerate().map(|(index, theme)| {
                    let id = theme.id;
                    self.pill(("theme", index + 1), t(theme.french, theme.english), self.settings.theme == id, cx, move |this, _, _| {
                        this.settings.choose_theme(Some(id));
                        this.save_settings();
                    })
                }));
                let night = settings::Settings { backdrop: "nuit".into(), ..self.settings.clone() }.sky();
                let backdrops = horizon::choices()
                    .chain([("nuit", t("Nuit étoilée", "Starry night"), night), ("uni", t("Uni", "Plain"), None)])
                    .enumerate()
                    .map(|(index, (id, label, sky))| {
                        horizon::tile(label, sky, id == "nuit", self.settings.backdrop == id, false)
                            .id(("backdrop", index))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.choose_backdrop(id);
                                this.save_settings();
                                cx.notify();
                            }))
                    })
                    .collect::<Vec<_>>();
                let language = self.settings.language.clone();
                let languages = [(None, t("Celle de Windows", "Same as Windows")), (Some("fr"), "Français"), (Some("en"), "English")]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (code, label))| {
                        self.pill(("language", index), label, language.as_deref() == code, cx, move |this, _, _| {
                            this.settings.language = code.map(str::to_string);
                            crate::dev::set_language(code);
                            this.save_settings();
                        })
                    })
                    .collect();
                let docked = self.docked;
                vec![
                    Self::setting_tall(
                        t("Page d'accueil", "Home page"),
                        if self.horizon.by_hand == Some(true) {
                            t("Sans carte graphique active, le fond reste uni.", "Without an active graphics card, the background stays plain.")
                        } else {
                            t("Le fond quand aucun onglet n'est ouvert. Il s'anime quelques secondes, puis s'arrête.", "The background when no tab is open. It moves for a few seconds, then stops.")
                        },
                        div().grid().grid_cols(5).gap(px(10.)).children(backdrops),
                    ),
                    Self::setting_tall(
                        t("Couleurs", "Colors"),
                        t("Celles des boutons et des panneaux. Toutes restent sombres.", "Those of the buttons and panels. All of them stay dark."),
                        div().flex().child(super::look::group(div().flex().gap(px(6.)), "colors", true, themes)),
                    ),
                    Self::setting(
                        t("Verre liquide", "Liquid glass"),
                        t("Un reflet discret sur la barre d'adresse et l'onglet actif.", "A discreet reflection on the address bar and the active tab."),
                        self.on_off("glass", self.settings.glass, cx, |this, on| {
                            this.settings.glass = on;
                            this.save_settings();
                        }),
                    ),
                    Self::setting(
                        t("Barre latérale", "Sidebar"),
                        t("Ctrl+S la masque ; elle revient quand la souris touche le bord gauche.", "Ctrl+S hides it; it slides back in when the pointer touches the left edge."),
                        vec![
                            self.pill(("sidebar", 0usize), t("Au survol", "On hover"), !docked, cx, move |this, window, cx| {
                                if this.docked {
                                    this.run(Command::ToggleSidebar, window, cx);
                                }
                            }),
                            self.pill(("sidebar", 1usize), t("Toujours visible", "Always visible"), docked, cx, move |this, window, cx| {
                                if !this.docked {
                                    this.run(Command::ToggleSidebar, window, cx);
                                }
                            }),
                        ],
                    ),
                    Self::setting(
                        t("Onglets en veille", "Sleeping tabs"),
                        t(
                            "Un onglet que vous ne regardez plus depuis dix minutes se met en pause et rend sa mémoire. Il reprend dès que vous y revenez ; un onglet qui joue du son ne s'endort pas.",
                            "A tab you have not looked at for ten minutes pauses and gives its memory back. It resumes as soon as you return; a tab playing sound never sleeps.",
                        ),
                        self.on_off("sleep-tabs", self.settings.sleep_tabs, cx, |this, on| {
                            this.settings.sleep_tabs = on;
                            this.settings.save();
                        }),
                    ),
                    Self::setting(
                        t("Aperçu des onglets", "Tab previews"),
                        t(
                            "Une miniature de la page quand la souris s'attarde sur un onglet de la barre latérale.",
                            "A small picture of the page when the mouse rests on a tab in the sidebar.",
                        ),
                        self.on_off("tab-preview", self.settings.tab_preview, cx, |this, on| {
                            this.settings.tab_preview = on;
                            this.settings.save();
                        }),
                    ),
                    Self::setting(
                        t("Vidéo flottante", "Floating video"),
                        t(
                            "Une vidéo qui joue continue dans une petite fenêtre quand vous quittez son onglet. Désactivée, elle ne sort qu'avec Ctrl+Maj+P ou le bouton du lecteur.",
                            "A playing video carries on in a small window when you leave its tab. When off, it only pops out with Ctrl+Shift+P or the player button.",
                        ),
                        self.on_off("float-video", self.settings.float_video, cx, |this, on| {
                            this.settings.float_video = on;
                            this.settings.save();
                        }),
                    ),
                    self.tidy_setting(cx),
                    self.tidy_model_setting(cx),
                    Self::setting(t("Langue", "Language"), t("La langue de l'interface de Vela.", "The language of Vela's interface."), languages),
                ]
                .into_iter()
                .chain(self.tweaks_rows(cx))
                .collect()
            }
            Section::Search => {
                let engines = SEARCH_ENGINES
                    .iter()
                    .enumerate()
                    .map(|(index, engine)| {
                        let id = engine.id;
                        self.pill(("engine", index), engine.name, self.settings.search == id, cx, move |this, _, _| {
                            this.settings.search = id.to_string();
                            this.save_settings();
                        })
                    })
                    .collect();
                let assistants = ASSISTANTS
                    .iter()
                    .enumerate()
                    .map(|(index, assistant)| {
                        let id = assistant.id;
                        self.pill(("assistant", index), assistant.name, self.settings.assistant == id, cx, move |this, _, _| {
                            this.settings.assistant = id.to_string();
                            this.save_settings();
                        })
                    })
                    .collect();
                vec![
                    Self::setting(t("Moteur de recherche", "Search engine"), t("Celui de la barre de commande (Ctrl+T).", "The one used by the command bar (Ctrl+T)."), engines),
                    Self::setting(
                        t("Suggestions pendant la frappe", "Suggestions as you type"),
                        t("Ce que vous tapez est envoyé au moteur de recherche pour proposer des recherches.", "What you type is sent to the search engine to suggest searches."),
                        self.on_off("suggestions", self.settings.suggestions, cx, |this, on| {
                            this.settings.suggestions = on;
                            this.save_settings();
                        }),
                    ),
                    Self::setting(
                        t("Assistant", "Assistant"),
                        t("Où part une question posée avec « ai … », Ctrl+E ou Ctrl+Entrée.", "Where a question asked with \"ai …\", Ctrl+E or Ctrl+Enter goes."),
                        assistants,
                    ),
                ]
            }
            Section::Privacy => {
                let loaded = self.ad_blocker().is_some();
                let status = if loaded {
                    t("uBlock Origin Lite est actif.", "uBlock Origin Lite is active.")
                } else if blocker::installed() {
                    t("Installé, en cours de chargement. Redémarrez Vela s'il reste inactif.", "Installed, loading. Restart Vela if it stays inactive.")
                } else {
                    t("Pas encore installé. Vela le télécharge depuis son dépôt officiel (9 Mo).", "Not installed yet. Vela downloads it from its official repository (9 MB).")
                };
                let mut blocker_controls = vec![self.pill(
                    "blocker-install",
                    if blocker::installed() { t("Mettre à jour", "Update") } else { t("Installer", "Install") },
                    !blocker::installed(),
                    cx,
                    |this, _, cx| this.install_blocker(cx),
                )];
                if loaded {
                    blocker_controls.push(self.pill("blocker-open", t("Réglages avancés", "Advanced"), false, cx, |this, window, cx| {
                        this.panel = None;
                        this.run(Command::AdBlocker, window, cx);
                    }));
                }
                let level = self.settings.blocker_level;
                let set_level = |level: u8| {
                    move |this: &mut Self, _: &mut Window, _: &mut Context<Self>| {
                        this.settings.blocker_level = level;
                        this.save_settings();
                        this.configure_blocker();
                    }
                };
                let strict = self.settings.strict_tracking || self.settings.private;
                let set_tracking = |strict: bool| {
                    move |this: &mut Self, _: &mut Window, _: &mut Context<Self>| {
                        this.settings.strict_tracking = strict;
                        this.save_settings();
                        this.engine.send(Cmd::TrackingPrevention { strict });
                    }
                };
                let mut rows = vec![
                    Self::setting(t("Bloqueur de publicité", "Ad blocker"), status, blocker_controls),
                    Self::setting(
                        t("Niveau de blocage", "Blocking level"),
                        t("Maximal bloque aussi les publicités dans les vidéos et les bandeaux de cookies ; il peut casser certains sites.", "Maximum also blocks in-video ads and cookie banners; it can break some sites."),
                        vec![
                            self.pill(("level", 2usize), "Standard", level < 3, cx, set_level(2)),
                            self.pill(("level", 3usize), t("Maximal", "Maximum"), level >= 3, cx, set_level(3)),
                        ],
                    ),
                    Self::setting(
                        t("Bloquer les pubs Twitch", "Block Twitch ads"),
                        t(
                            "Remplace les pubs des streams par le flux sans pub. S'applique au prochain chargement de Twitch.",
                            "Swaps stream ads for the ad-free stream. Applies the next time Twitch loads.",
                        ),
                        self.on_off("twitch-ads", self.settings.block_twitch_ads, cx, |this, on| {
                            this.settings.block_twitch_ads = on;
                            this.settings.save();
                            this.engine.send(Cmd::SetTwitchAdBlock(on));
                        }),
                    ),
                    Self::setting(
                        t("Protection contre le pistage", "Tracking prevention"),
                        t("Le moteur bloque les traqueurs connus. Stricte en bloque davantage et peut casser certains sites ; une fenêtre privée est toujours stricte.", "The engine blocks known trackers. Strict blocks more of them and can break some sites; a private window is always strict."),
                        vec![
                            self.pill(("tracking", 0usize), t("Équilibrée", "Balanced"), !strict, cx, set_tracking(false)),
                            self.pill(("tracking", 1usize), t("Stricte", "Strict"), strict, cx, set_tracking(true)),
                        ],
                    ),
                    Self::setting(
                        t("Mots de passe", "Passwords"),
                        t("Vela propose de les enregistrer. Ils sont gardés par le moteur, chiffrés par Windows pour votre compte.", "Vela offers to save them. They are kept by the engine, encrypted by Windows for your account."),
                        Vec::new(),
                    ),
                ];
                rows.extend(self.clear_rows(cx));
                rows.extend(self.recall_rows(cx));
                rows
            }
            Section::Data => {
                let mut rows = self.permission_rows(cx);
                // Un import par navigateur trouvé sur cet ordinateur.
                for (index, source) in import::detected().into_iter().enumerate() {
                    let what = match source {
                        Source::Arc => t("Espaces, dossiers, onglets épinglés et ouverts, favoris du haut, historique.", "Spaces, folders, pinned and open tabs, top favorites, history."),
                        Source::Zen => t("Espaces, Essentiels, onglets épinglés et ouverts, historique et favoris.", "Spaces, Essentials, pinned and open tabs, history and bookmarks."),
                        _ if source.has_tabs() => t("Onglets ouverts et épinglés, historique et favoris.", "Open and pinned tabs, history and bookmarks."),
                        _ => t("Historique et favoris, pour la barre de commande.", "History and bookmarks, for the command bar."),
                    };
                    rows.push(Self::setting(
                        source.name(),
                        self.arc_report(false).filter(|_| source == Source::Arc).unwrap_or_else(|| what.into()),
                        vec![self.pill(("import", index), t("Importer", "Import"), false, cx, move |this, _, cx| this.import_from(source, cx))],
                    ));
                }
                rows.extend(self.arc_rows(cx));
                rows.push(Self::setting(
                    t("Mots de passe", "Passwords"),
                    t("Aucun import ne lit vos mots de passe.", "No import reads your passwords."),
                    Vec::new(),
                ));
                rows.push(Self::setting(
                    t("Historique", "History"),
                    t("Les pages visitées, à chercher, à retirer ou à effacer.", "Visited pages, to search, remove or clear."),
                    vec![self.pill("open-history", t("Ouvrir", "Open"), false, cx, |this, window, cx| {
                        this.panel = None;
                        this.toggle_history_panel(window, cx);
                    })],
                ));
                rows.push(Self::setting(
                    t("Favoris", "Bookmarks"),
                    t("Les pages gardées, à ouvrir, renommer ou retirer.", "Saved pages, to open, rename or remove."),
                    vec![self.pill("open-bookmarks", t("Ouvrir", "Open"), false, cx, |this, window, cx| {
                        this.panel = None;
                        this.toggle_bookmarks_panel(window, cx);
                    })],
                ));
                rows.push(Self::setting(
                    t("Vos données", "Your data"),
                    t("Tout reste sur cet ordinateur, dans un seul dossier.", "Everything stays on this computer, in one folder."),
                    vec![self.pill("open-data", t("Ouvrir le dossier", "Open folder"), false, cx, |_, _, _| {
                        let _ = std::process::Command::new("explorer").arg(store::data_dir()).spawn();
                    })],
                ));
                rows
            }
            Section::Extensions => self.extension_rows(cx),
            Section::Links => self.rules_rows(cx),
            Section::Account => self.account_rows(cx),
            Section::Devices => self.devices_rows(cx),
            Section::About => vec![
                Self::setting(
                    "Vela",
                    format!("{} {}", t("Version", "Version"), update::current()),
                    vec![self.pill("check-update", t("Rechercher une mise à jour", "Check for updates"), false, cx, |this, _, cx| this.check_update(cx))],
                ),
                Self::setting(
                    t("Nouveautés", "What's new"),
                    t("Ce qui a changé dans cette version de Vela.", "What changed in this version of Vela."),
                    vec![self.pill("whats-new", t("Afficher", "Show"), false, cx, |this, window, cx| this.show_current_whats_new(window, cx))],
                ),
                Self::setting(
                    t("Tour de bienvenue", "Welcome tour"),
                    t("Les gestes de Vela en une minute, à faire dans le navigateur.", "Vela's gestures in one minute, right in the browser."),
                    vec![self.pill("tour", t("Lancer", "Start"), false, cx, |this, window, cx| this.tour_start(None, window, cx))],
                ),
                Self::setting(
                    t("Navigateur par défaut", "Default browser"),
                    if self.is_default {
                        t("Les liens que vous ouvrez dans vos autres applications arrivent dans Vela.", "Links you open in your other apps arrive in Vela.")
                    } else {
                        t(
                            "Pour que les liens de vos autres applications s'ouvrent dans Vela. Windows vous demande de confirmer dans ses réglages.",
                            "So that links from your other apps open in Vela. Windows asks you to confirm in its settings.",
                        )
                    },
                    if self.is_default {
                        vec![self.choice("is-default", t("Vela est le navigateur par défaut", "Vela is the default browser"), true, cx, |_, _, _| {})]
                    } else {
                        vec![self.pill("make-default", t("Définir par défaut", "Make default"), false, cx, |this, _, cx| this.make_default(cx))]
                    },
                ),
                Self::setting(
                    t("Soutenir le projet", "Support the project"),
                    t("Le tester, signaler un bug, donner votre avis : c'est ce qui aide le plus.", "Trying it, reporting a bug, giving your opinion: that is what helps most."),
                    vec![
                        self.pill("report", t("Signaler un bug", "Report a bug"), false, cx, |this, window, cx| {
                            this.open_link(&format!("{REPOSITORY}/issues/new/choose"), window, cx)
                        }),
                        self.pill("support", t("Soutenir", "Support"), false, cx, |this, window, cx| {
                            this.open_link(&format!("{REPOSITORY}#support"), window, cx)
                        }),
                    ],
                ),
                Self::setting(
                    t("Mentions légales", "Legal"),
                    t("Logiciel libre (GPL-3.0), fourni sans garantie.", "Free software (GPL-3.0), provided without warranty."),
                    vec![
                        self.pill("legal", t("Mentions légales", "Legal notice"), false, cx, |this, window, cx| {
                            this.open_link(&format!("{REPOSITORY}/blob/main/LEGAL.md"), window, cx)
                        }),
                        self.pill("privacy", t("Confidentialité", "Privacy"), false, cx, |this, window, cx| {
                            this.open_link(&format!("{REPOSITORY}/blob/main/PRIVACY.md"), window, cx)
                        }),
                        self.pill("licences", t("Licences", "Licences"), false, cx, |this, window, cx| {
                            this.open_link(&format!("{REPOSITORY}/blob/main/NOTICE.md"), window, cx)
                        }),
                    ],
                ),
            ],
        }
    }

    /// Une ombre au bas des réglages, tant qu'il reste des lignes dessous.
    fn more_below(&self) -> impl IntoElement {
        let scroll = self.settings_scroll.clone();
        gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let left = f32::from(scroll.max_offset().height + scroll.offset().y);
                if left <= 0.0 {
                    return;
                }
                let panel = gpui::Hsla::from(rgb(th().panel));
                window.paint_quad(gpui::fill(
                    bounds,
                    gpui::linear_gradient(
                        0.,
                        gpui::linear_color_stop(panel.opacity((left / 24.0).min(1.0)), 0.),
                        gpui::linear_color_stop(panel.opacity(0.), 1.),
                    ),
                )
                // (le coin arrondi du panneau, bordure déduite)
                .corner_radii(gpui::Corners { bottom_right: px(15.), ..Default::default() }));
            },
        )
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .h(px(44.))
    }

    pub(super) fn settings_panel(&self, section: Section, bounds: Bounds<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let mut sections = Vec::new();
        let navigation = div().w(px(190.)).flex_none().h_full().p(px(12.)).flex().flex_col().gap(px(2.)).child(
            div().px(px(10.)).pt(px(6.)).pb(px(12.)).text_size(px(15.)).font_weight(gpui::FontWeight::SEMIBOLD).child(t("Réglages", "Settings")),
        );
        for (index, (item, glyph, french, english)) in SECTIONS.into_iter().enumerate() {
            let selected = item == section;
            sections.push(
                div()
                    .id(("section", index))
                    .h(px(34.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .text_color(if selected { rgb(th().text) } else { rgb(th().dim) })
                    .when(selected, |row| super::look::chosen(row, 0xffffff17))
                    .when(!selected, |row| row.hover(|style| style.bg(rgba(th().hover))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.panel = Some(item);
                        cx.notify();
                    }))
                    .child(div().w(px(16.)).font_family(ICONS).text_size(px(13.)).child(glyph))
                    .child(t(french, english))
                    .into_any_element(),
            );
        }
        let navigation = super::look::group(navigation, "sections-glow", false, sections);

        let title = SECTIONS
            .iter()
            .find(|(item, ..)| *item == section)
            .map(|(_, _, french, english)| t(french, english))
            .unwrap_or_default();
        let content = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(54.))
                    .flex_none()
                    .px(px(24.))
                    .flex()
                    .items_center()
                    .child(div().flex_1().text_size(px(15.)).font_weight(gpui::FontWeight::MEDIUM).child(title))
                    .child(
                        div()
                            .id("settings-close")
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.))
                            .font_family(ICONS)
                            .text_size(px(10.))
                            .text_color(rgb(th().dim))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgba(th().hover)).text_color(rgb(th().text)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_panel(cx);
                            }))
                            .child("\u{E8BB}"),
                    ),
            )
            .child(
                div()
                    .id("settings-content")
                    .flex_1()
                    .min_h_0()
                    .px(px(24.))
                    .pb(px(16.))
                    .overflow_y_scroll()
                    .track_scroll(&self.settings_scroll)
                    .children(self.section_rows(section, cx)),
            )
            .child(self.more_below());

        div()
            .absolute()
            .left(bounds.origin.x)
            .top(bounds.origin.y)
            .w(bounds.size.width)
            .h(bounds.size.height)
            .rounded(px(16.))
            .bg(rgb(th().panel))
            .border_1()
            .border_color(rgba(th().stroke))
            .map(super::look::raised)
            .overflow_hidden()
            .flex()
            .child(navigation)
            .child(div().w(px(1.)).h_full().flex_none().bg(rgba(th().stroke)))
            .child(content)
            .into_any_element()
    }
}
