//! Les extensions dans les réglages : celles qui sont installées, et comment en
//! ajouter une depuis le Chrome Web Store.

use gpui::{prelude::*, AnyElement, Context, Entity, SharedString};
use vela_shell::trace::mark;

use super::{settings_view::Section, Browser};
use crate::{
    dev::t,
    engine::{Cmd, ExtensionState},
    extensions::{self, Installed},
    text_input::TextInput,
};

pub(super) struct ExtensionsState {
    /// Le champ où coller le lien d'une extension du Store.
    input: Entity<TextInput>,
    /// Ce qu'il y a dans le dossier des extensions, relu pendant que la
    /// section est ouverte (`None` tant qu'elle ne l'a pas été).
    pub(super) installed: Option<Vec<Installed>>,
    /// Une installation est en cours.
    installing: bool,
    /// Pourquoi la dernière installation n'a pas abouti : reste à l'écran.
    error: Option<SharedString>,
}

impl ExtensionsState {
    pub fn new(cx: &mut Context<Browser>) -> Self {
        Self {
            input: cx.new(|cx| TextInput::new(("Lien du Chrome Web Store", "Chrome Web Store link"), cx)),
            installed: None,
            installing: false,
            error: None,
        }
    }
}

impl Browser {
    /// À chaque battement : garder la liste des dossiers à jour tant que la
    /// section est ouverte, et l'oublier sinon.
    pub(super) fn extensions_tick(&mut self, cx: &mut Context<Self>) {
        if self.panel != Some(Section::Extensions) {
            self.extensions_panel.installed = None;
        } else if self.extensions_panel.installed.is_none() || self.every(60) {
            let found = extensions::list();
            if self.extensions_panel.installed.as_ref() != Some(&found) {
                self.extensions_panel.installed = Some(found);
                cx.notify();
            }
        }
    }

    /// Le moteur, s'il a chargé cette extension : par son identifiant (ce que
    /// donne le Store), sinon par son nom (uBlock Origin Lite, installé à part).
    fn loaded(&self, extension: &Installed) -> Option<&ExtensionState> {
        self.extensions
            .iter()
            .find(|state| state.id == extension.folder)
            .or_else(|| self.extensions.iter().find(|state| state.name == extension.name))
    }

    /// Installe depuis ce que la personne a collé (un lien ou un identifiant).
    pub(super) fn install_extension(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.extensions_panel.installing {
            return;
        }
        let Some(id) = extensions::store_id(text) else {
            self.extensions_panel.error = Some(
                t(
                    "Collez le lien de la page de l'extension dans le Chrome Web Store (chromewebstore.google.com/detail/…).",
                    "Paste the link of the extension's page in the Chrome Web Store (chromewebstore.google.com/detail/…).",
                )
                .into(),
            );
            return;
        };
        if self.extensions.iter().any(|state| state.id == id) {
            self.extensions_panel.error = Some(t("Cette extension est déjà installée.", "This extension is already installed.").into());
            return;
        }
        self.extensions_panel.installing = true;
        self.extensions_panel.error = None;
        let installing = cx.background_spawn(async move { extensions::install(&id) });
        cx.spawn(async move |this, cx| {
            let result = installing.await;
            let _ = this.update(cx, |this, cx| {
                this.extensions_panel.installing = false;
                match result {
                    Ok(extension) => {
                        mark(&format!("extension installée : {} ({})", extension.name, extension.folder));
                        this.engine.send(Cmd::SyncExtensions);
                        this.extensions_panel.input.update(cx, |input, cx| input.set_text("", false, cx));
                        this.extensions_panel.installed = Some(extensions::list());
                        this.say(format!("{} : {}", t("Extension installée", "Extension installed"), extension.name));
                    }
                    Err(error) => {
                        mark(&format!("ECHEC installation d'extension : {error}"));
                        this.say(t("Installation impossible", "Install failed"));
                        this.extensions_panel.error = Some(error.into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Entrée dans le champ : installer.
    pub(super) fn extensions_enter(&mut self, cx: &mut Context<Self>) {
        let text = self.extensions_panel.input.read(cx).text().to_string();
        self.install_extension(&text, cx);
    }

    fn set_extension(&mut self, id: String, on: bool) {
        self.engine.send(Cmd::ExtensionEnable { id, on });
    }

    /// Retire du moteur, puis le dossier, puis relit : sans le dossier, le
    /// moteur la rechargerait au prochain démarrage.
    pub(super) fn remove_extension(&mut self, folder: &str) {
        // (retirée par l'utilisateur : le compte le saura)
        self.docs_extension_removed(folder);
        self.drop_extension(folder);
    }

    /// Le retrait lui-même, sans le dire au compte (il vient peut-être de lui).
    pub(super) fn drop_extension(&mut self, folder: &str) {
        if let Some(state) = self.extensions.iter().find(|state| state.id == folder).cloned().or_else(|| {
            let name = extensions::list().into_iter().find(|extension| extension.folder == folder)?.name;
            self.extensions.iter().find(|state| state.name == name).cloned()
        }) {
            self.engine.send(Cmd::ExtensionRemove { id: state.id });
        }
        match extensions::remove(folder) {
            Ok(()) => self.say(t("Extension retirée", "Extension removed")),
            Err(error) => self.say(error),
        }
        self.extensions_panel.installed = Some(extensions::list());
        self.engine.send(Cmd::SyncExtensions);
    }

    /// Essais : `ext-install:<lien ou id>`, `ext-off:<id>`, `ext-on:<id>`, `ext-remove:<id>`.
    pub(super) fn extensions_dev_action(&mut self, name: &str, argument: &str, cx: &mut Context<Self>) {
        match name {
            "ext-install" => self.install_extension(argument, cx),
            "ext-off" => self.set_extension(argument.to_string(), false),
            "ext-on" => self.set_extension(argument.to_string(), true),
            "ext-remove" => self.remove_extension(argument),
            _ => {}
        }
    }

    pub(super) fn extension_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        for (index, extension) in self.extensions_panel.installed.iter().flatten().enumerate() {
            let loaded = self.loaded(extension);
            let state = match loaded {
                Some(state) if state.enabled => t("active", "on"),
                Some(_) => t("désactivée", "off"),
                None => t("pas chargée par le moteur", "not loaded by the engine"),
            };
            let detail = if extension.version.is_empty() { state.to_string() } else { format!("{} · {state}", extension.version) };

            let mut controls = Vec::new();
            if let Some(loaded) = loaded {
                let (on, off) = (loaded.id.clone(), loaded.id.clone());
                let turned_on = self.pill(("extension-on", index), t("Activée", "On"), loaded.enabled, cx, move |this, _, _| {
                    this.set_extension(on.clone(), true)
                });
                let turned_off = self.pill(("extension-off", index), t("Désactivée", "Off"), !loaded.enabled, cx, move |this, _, _| {
                    this.set_extension(off.clone(), false)
                });
                // Seul ce choix-là est une capsule, et chaque extension a la sienne.
                let name = SharedString::from(format!("extension-{index}"));
                controls.push(super::look::group(gpui::div().flex().gap(gpui::px(6.)), name, true, vec![turned_on, turned_off]).into_any_element());
                // Pas de barre d'outils d'extensions : leurs pages s'ouvrent dans un onglet.
                for (kind, page, label) in [
                    ("extension-popup", &extension.popup, t("Ouvrir", "Open")),
                    ("extension-options", &extension.options, t("Options", "Options")),
                ] {
                    if let Some(page) = page {
                        let url = format!("chrome-extension://{}/{page}", loaded.id);
                        controls.push(self.pill((kind, index), label, false, cx, move |this, window, cx| this.open_link(&url, window, cx)));
                    }
                }
            }
            let folder = extension.folder.clone();
            controls.push(self.pill(("extension-remove", index), t("Retirer", "Remove"), false, cx, move |this, _, _| {
                this.remove_extension(&folder)
            }));
            rows.push(Self::setting_apart(extension.name.clone(), detail, controls));
        }
        if rows.is_empty() {
            rows.push(Self::setting(
                t("Aucune extension", "No extensions"),
                t("Ajoutez-en une depuis le Chrome Web Store ci-dessous.", "Add one from the Chrome Web Store below."),
                Vec::new(),
            ));
        }

        let installing = self.extensions_panel.installing;
        rows.push(Self::setting(
            t("Ajouter une extension", "Add an extension"),
            if installing {
                t("Installation…", "Installing…")
            } else {
                t(
                    "Collez le lien de sa page dans le Chrome Web Store, puis Entrée.",
                    "Paste the link of its Chrome Web Store page, then press Enter.",
                )
            },
            vec![
                self.field("extension-link", &self.extensions_panel.input, 200.0, cx),
                self.pill(
                    "extension-install",
                    if installing { t("Installation…", "Installing…") } else { t("Installer", "Install") },
                    !installing,
                    cx,
                    |this, _, cx| this.extensions_enter(cx),
                ),
            ],
        ));
        if let Some(error) = &self.extensions_panel.error {
            rows.push(Self::setting(t("L'installation n'a pas abouti", "The install did not go through"), error.clone(), Vec::new()));
        }
        rows.push(Self::setting(
            t("À savoir", "Good to know"),
            t(
                "Les extensions agissent dans les pages : bloqueurs, mode sombre, traducteurs… Vela n'a pas de barre d'outils d'extensions : la fenêtre d'une extension s'ouvre dans un onglet, avec « Ouvrir ». Le moteur ne charge que les extensions au format récent (Manifest V3). Elles viennent du Chrome Web Store et ne sont pas vérifiées par Vela : installez seulement celles en lesquelles vous avez confiance.",
                "Extensions act inside pages: blockers, dark mode, translators… Vela has no extension toolbar: an extension's window opens in a tab, with \"Open\". The engine only loads extensions in the recent format (Manifest V3). They come from the Chrome Web Store and are not vetted by Vela: only install the ones you trust.",
            ),
            Vec::new(),
        ));
        rows
    }
}
