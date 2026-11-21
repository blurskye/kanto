//! Media & voice: the models that make images, video, transcripts, spoken replies and calls, and how
//! their output looks. Changes apply to new work only.

use super::layout::{
    card, input_at, labelled, note, outline_button, primary_button, row, row_text, run, section,
    segment, switch,
};
use super::modal;
use super::models::retry_read;

#[cfg(test)]
mod tests;
use crate::composer::input::{InputEvent, TextInput};
use crate::session::Session;
use crate::theme::{px, Theme};
use crate::{dropdown, icons};
use gpui::{div, prelude::*, ClickEvent, Context, Div, Entity, Render, Subscription, Window};
use kanto_client::media_settings::MediaSettingsConnection;
use kanto_contracts::media_settings::{
    MediaChoice, MediaChoices, MediaKind, MediaSettings, MediaSettingsView, SaveMediaSettings,
    VideoPeople,
};
use kanto_contracts::providers::pools::ModelSelection;

const SAVE_ERROR: &str = "Couldn't save the media settings. Try again.";

/// The video lengths offered. Automatic sends no length, so the model chooses its own.
const VIDEO_LENGTHS: [(&str, Option<u8>); 4] = [
    ("Automatic", None),
    ("4", Some(4)),
    ("6", Some(6)),
    ("8", Some(8)),
];

/// The people choices for a video, in the order shown.
const VIDEO_PEOPLE: [(&str, VideoPeople); 3] = [
    ("Provider default", VideoPeople::ProviderDefault),
    ("Adults only", VideoPeople::AdultsOnly),
    ("Adults and children", VideoPeople::AdultsAndChildren),
];

const IMAGE_SIZES: [&str; 4] = ["auto", "1024x1024", "1536x1024", "1024x1536"];
const IMAGE_QUALITIES: [&str; 4] = ["auto", "low", "medium", "high"];
const IMAGE_FORMATS: [&str; 3] = ["png", "jpeg", "webp"];
const IMAGE_BACKGROUNDS: [&str; 3] = ["auto", "opaque", "transparent"];
const VIDEO_SIZES: [&str; 2] = ["1280x720", "720x1280"];
const SPEECH_VOICES: [&str; 6] = ["alloy", "echo", "fable", "onyx", "nova", "shimmer"];
const SPEECH_FORMATS: [&str; 6] = ["wav", "mp3", "opus", "aac", "flac", "pcm"];
const CALL_VOICES: [&str; 10] = [
    "alloy", "ash", "ballad", "coral", "echo", "sage", "shimmer", "verse", "marin", "cedar",
];

/// A choice field whose value the settings hold as text.
#[derive(Clone, Copy)]
enum Field {
    ImageSize,
    ImageQuality,
    ImageFormat,
    ImageBackground,
    VideoSize,
    VideoLength,
    VideoPeople,
    SpeechVoice,
    SpeechFormat,
    CallVoice,
}

/// A yes-or-no setting.
#[derive(Clone, Copy)]
enum Flag {
    Timestamps,
    ProviderUpload,
    Microphone,
    Autoplay,
}

/// The label a video length shows.
fn video_length_label(seconds: Option<u8>) -> &'static str {
    VIDEO_LENGTHS
        .iter()
        .find(|(_, choice)| *choice == seconds)
        .map_or("Automatic", |(label, _)| *label)
}

/// The label a video's people choice shows.
fn video_people_label(people: VideoPeople) -> &'static str {
    VIDEO_PEOPLE
        .iter()
        .find(|(_, choice)| *choice == people)
        .map_or("Provider default", |(label, _)| *label)
}

/// The media settings page.
pub struct MediaPage {
    session: Session,
    /// The settings as last read or saved, with the revision a save must name.
    saved: Option<MediaSettingsView>,
    /// The revision the draft was made from. It differs from the saved one when someone else saved.
    base_revision: i64,
    /// The settings being edited. Changes stay here until a save or a discard.
    draft: Option<MediaSettings>,
    choices: Option<MediaChoices>,
    language: Entity<TextInput>,
    speed: Entity<TextInput>,
    capture: Entity<TextInput>,
    _subscriptions: Vec<Subscription>,
    busy: bool,
    message: Option<String>,
    choosing: Option<MediaKind>,
    inspecting: Option<MediaKind>,
}

impl MediaPage {
    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let language = cx.new(|cx| TextInput::new(cx, "Language code, like en", false, false));
        let speed = cx.new(|cx| TextInput::new(cx, "100", false, false));
        let capture = cx.new(|cx| TextInput::new(cx, "60", false, false));
        let subscriptions = [language.clone(), speed.clone(), capture.clone()]
            .into_iter()
            .map(|input| {
                cx.subscribe(&input, |this: &mut Self, _input, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Changed) {
                        this.sync_text(cx);
                    }
                })
            })
            .collect();
        Self {
            session,
            saved: None,
            base_revision: 0,
            draft: None,
            choices: None,
            language,
            speed,
            capture,
            _subscriptions: subscriptions,
            busy: false,
            message: None,
            choosing: None,
            inspecting: None,
        }
    }

    /// Reads the saved settings and the model choices each time the page opens. Unsaved edits stay.
    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        self.reload(false, cx);
    }

    fn reload(&mut self, discard_draft: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                let (view, choices) = futures_util::join!(
                    retry_read(|| connection.load_media_settings()),
                    retry_read(|| connection.media_choices()),
                );
                Ok((view.ok(), choices.ok()))
            },
            move |page, result, cx| {
                let (view, choices) = result.unwrap_or_default();
                page.finish_read(view, choices, discard_draft, cx);
            },
        );
    }

    fn finish_read(
        &mut self,
        view: Option<MediaSettingsView>,
        choices: Option<MediaChoices>,
        discard_draft: bool,
        cx: &mut Context<Self>,
    ) {
        self.busy = false;
        if let Some(choices) = choices.filter(|choices| !choices.partial || self.choices.is_none())
        {
            self.choices = Some(choices);
        }
        if let Some(view) = view {
            self.accept(view, cx);
            if discard_draft {
                self.discard(cx);
            }
        }
        cx.notify();
    }

    /// Takes a saved view. A draft with unsaved edits stays; a draft without them moves to the
    /// new settings. The saved view always updates, so a save names the current revision.
    fn accept(&mut self, view: MediaSettingsView, cx: &mut Context<Self>) {
        let clean = match (&self.saved, &self.draft) {
            (Some(saved), Some(draft)) => draft == &saved.settings,
            _ => true,
        };
        if clean {
            self.draft = Some(view.settings.clone());
            self.base_revision = view.revision;
            self.show_text(&view.settings, cx);
        }
        self.saved = Some(view);
        cx.notify();
    }

    /// Puts the settings' text values into the three text fields.
    fn show_text(&self, settings: &MediaSettings, cx: &mut Context<Self>) {
        let language = settings.transcription.language.clone().unwrap_or_default();
        let speed = settings.speech.speed_percent.to_string();
        let capture = settings.privacy.capture_limit_seconds.to_string();
        self.language
            .update(cx, |input, cx| input.set_text(&language, cx));
        self.speed
            .update(cx, |input, cx| input.set_text(&speed, cx));
        self.capture
            .update(cx, |input, cx| input.set_text(&capture, cx));
    }

    /// Copies what the text fields hold into the draft. A number that does not parse keeps the
    /// value it had, as the web app does.
    fn sync_text(&mut self, cx: &mut Context<Self>) {
        let language = self.language.read(cx).text().to_owned();
        let speed = self.speed.read(cx).text().trim().parse::<u16>().ok();
        let capture = self.capture.read(cx).text().trim().parse::<u16>().ok();
        if let Some(draft) = self.draft.as_mut() {
            draft.transcription.language = (!language.is_empty()).then_some(language);
            if let Some(speed) = speed {
                draft.speech.speed_percent = speed;
            }
            if let Some(capture) = capture {
                draft.privacy.capture_limit_seconds = capture;
            }
        }
        self.message = None;
        cx.notify();
    }

    fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut MediaSettings)) {
        if let Some(draft) = self.draft.as_mut() {
            change(draft);
            self.message = None;
            cx.notify();
        }
    }

    fn set_choice(&mut self, field: Field, value: String, cx: &mut Context<Self>) {
        self.edit(cx, move |draft| match field {
            Field::ImageSize => draft.image.size = value,
            Field::ImageQuality => draft.image.quality = value,
            Field::ImageFormat => draft.image.format = value,
            Field::ImageBackground => draft.image.background = value,
            Field::VideoSize => draft.video.size = value,
            Field::VideoLength => {
                if let Some((_, seconds)) = VIDEO_LENGTHS.iter().find(|(label, _)| *label == value)
                {
                    draft.video.seconds = *seconds;
                }
            }
            Field::VideoPeople => {
                if let Some((_, people)) = VIDEO_PEOPLE.iter().find(|(label, _)| *label == value) {
                    draft.video.people = *people;
                }
            }
            Field::SpeechVoice => draft.speech.voice = value,
            Field::SpeechFormat => draft.speech.format = value,
            Field::CallVoice => draft.realtime.voice = value,
        });
    }

    fn set_flag(&mut self, flag: Flag, on: bool, cx: &mut Context<Self>) {
        self.edit(cx, move |draft| match flag {
            Flag::Timestamps => draft.transcription.timestamps = on,
            Flag::ProviderUpload => draft.privacy.allow_provider_upload = on,
            Flag::Microphone => draft.privacy.allow_microphone = on,
            Flag::Autoplay => draft.privacy.autoplay_speech = on,
        });
    }

    fn set_selection(
        &mut self,
        kind: MediaKind,
        selection: Option<ModelSelection>,
        cx: &mut Context<Self>,
    ) {
        self.edit(cx, move |draft| draft.selections.set(kind, selection));
    }

    /// Discards the draft and takes the saved settings.
    fn discard(&mut self, cx: &mut Context<Self>) {
        let Some(saved) = self.saved.clone() else {
            return;
        };
        self.draft = Some(saved.settings.clone());
        self.base_revision = saved.revision;
        self.show_text(&saved.settings, cx);
        self.message = None;
        cx.notify();
    }

    /// Reads the saved settings again. Unlike a reopen, this drops the draft.
    fn reload_saved(&mut self, cx: &mut Context<Self>) {
        self.reload(true, cx);
    }

    /// Publishes the whole draft under the revision it was read at. A save made elsewhere blocks
    /// it until the draft is reloaded or discarded.
    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let (Some(saved), Some(draft)) = (self.saved.as_ref(), self.draft.as_ref()) else {
            return;
        };
        if draft == &saved.settings {
            self.message = Some("Nothing has changed.".to_owned());
            cx.notify();
            return;
        }
        if self.base_revision != saved.revision {
            self.message = Some(
                "These settings were changed somewhere else. Reload or discard your changes before saving."
                    .to_owned(),
            );
            cx.notify();
            return;
        }
        self.busy = true;
        self.message = None;
        let request = SaveMediaSettings {
            expected_revision: saved.revision,
            settings: draft.clone(),
        };
        let submitted = draft.clone();
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                if super::capture_settings_failures() {
                    return Err(String::new());
                }
                connection
                    .save_media_settings(request)
                    .await
                    .map_err(|error| error.to_string())
            },
            move |page, result, cx| page.finish_save(result, &submitted, cx),
        );
    }

    fn finish_save(
        &mut self,
        result: Result<MediaSettingsView, String>,
        submitted: &MediaSettings,
        cx: &mut Context<Self>,
    ) {
        self.busy = false;
        match result {
            Ok(view) => {
                self.base_revision = view.revision;
                if self.draft.as_ref() == Some(submitted) {
                    self.draft = Some(view.settings.clone());
                    self.show_text(&view.settings, cx);
                }
                self.saved = Some(view);
                self.message = None;
            }
            Err(_) => self.message = Some(SAVE_ERROR.to_owned()),
        }
        cx.notify();
    }

    /// One row of segments for a choice field. The selected value is filled.
    fn choice_field(
        &self,
        cx: &mut Context<Self>,
        theme: Theme,
        title: &'static str,
        field: Field,
        values: &[&str],
        current: &str,
    ) -> Div {
        let mut row = div().flex().flex_row().flex_wrap().gap(px(6.));
        for (index, value) in values.iter().enumerate() {
            let value = (*value).to_owned();
            let selected = value == current;
            let label = value.clone();
            let pick = cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.set_choice(field, value.clone(), cx)
            });
            row = row.child(segment((title, index), &label, selected, theme).on_click(pick));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(theme.secondary)
                    .child(title),
            )
            .child(row)
    }

    pub fn dismiss_dialog(&mut self, cx: &mut Context<Self>) -> bool {
        if self.choosing.take().is_some() || self.inspecting.take().is_some() {
            cx.notify();
            true
        } else {
            false
        }
    }

    /// One model dropdown per media capability.
    fn selection_row(
        &self,
        cx: &mut Context<Self>,
        theme: Theme,
        kind: MediaKind,
        choices: &[MediaChoice],
        selection: Option<&ModelSelection>,
    ) -> Div {
        let offered: Vec<_> = choices
            .iter()
            .filter(|choice| choice.kind == kind)
            .collect();
        let label = selection.map_or("Off", |saved| {
            offered
                .iter()
                .find(|choice| &choice.selection == saved)
                .map_or("Saved choice", |choice| choice.label.as_str())
        });
        let trigger = div()
            .id((kind.label(), 0_usize))
            .w(px(super::layout::CONTROL))
            .h(px(28.))
            .px(px(8.))
            .flex()
            .items_center()
            .justify_between()
            .rounded(px(6.))
            .border_1()
            .border_color(theme.line_strong)
            .text_size(px(13.))
            .cursor_pointer()
            .hover(move |s| s.bg(theme.hover))
            .active(move |s| s.bg(theme.selected))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.choosing = (this.choosing != Some(kind)).then_some(kind);
                cx.notify();
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(label.to_owned()),
            )
            .child(icons::icon(icons::CHEVRON_DOWN, px(14.), theme.muted));
        let menu = if self.choosing == Some(kind) {
            let mut menu = dropdown::surface(theme)
                .w(px(300.))
                .max_h(px(320.))
                .id("media-model-options")
                .overflow_y_scroll()
                .child(
                    outline_button("media-model-off", "Off", theme)
                        .border_0()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.choosing = None;
                            this.set_selection(kind, None, cx);
                        })),
                );
            for (index, choice) in offered.iter().enumerate() {
                let (label, selection) = model_option(choice);
                let mut option = div()
                    .id(("media-model-option", index))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .text_size(px(13.))
                    .child(label.to_owned());
                if let Some(selection) = selection.cloned() {
                    option = option
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.hover))
                        .active(move |s| s.bg(theme.selected))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.choosing = None;
                            this.set_selection(kind, Some(selection.clone()), cx);
                        }));
                } else {
                    option = option.text_color(theme.muted);
                }
                menu = menu.child(option);
            }
            Some(menu.into_any_element())
        } else {
            None
        };
        let title = match kind {
            MediaKind::Image => "Image generation",
            MediaKind::Video => "Video generation",
            MediaKind::Transcription => "Transcription",
            MediaKind::Speech => "Speech",
            MediaKind::Realtime => "Realtime voice",
        };
        row(theme, false)
            .child(
                div()
                    .id(("media-output-options", kind as usize))
                    .flex_1()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(theme.hover))
                    .active(move |s| s.bg(theme.selected))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.inspecting = Some(kind);
                        cx.notify();
                    }))
                    .child(row_text(title, "", theme)),
            )
            .child(dropdown::floating(
                trigger,
                menu,
                dropdown::Placement::Below { end: true },
                px(4.),
                cx.listener(|this, _, _, cx| {
                    this.choosing = None;
                    cx.notify();
                }),
            ))
    }

    fn flag(
        &self,
        cx: &mut Context<Self>,
        theme: Theme,
        id: usize,
        current: bool,
        flag: Flag,
        label: &'static str,
    ) -> Div {
        row(theme, matches!(flag, Flag::Autoplay | Flag::ProviderUpload))
            .child(row_text(label, "", theme))
            .child(switch(("media-flag", id), current, theme).on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| this.set_flag(flag, !current, cx)),
            ))
    }
}

fn model_option(choice: &MediaChoice) -> (&str, Option<&ModelSelection>) {
    (&choice.label, choice.available.then_some(&choice.selection))
}

impl Render for MediaPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let mut page = div().flex().flex_col();
        let (Some(saved), Some(draft)) = (self.saved.clone(), self.draft.clone()) else {
            return page;
        };
        let choices = self
            .choices
            .as_ref()
            .map_or(&[][..], |choices| choices.choices.as_slice());
        let mut models = card(theme);
        for kind in MediaKind::ALL {
            models = models.child(self.selection_row(
                cx,
                theme,
                kind,
                choices,
                draft.selections.get(kind).as_ref(),
            ));
        }
        let supports_image_edit = draft
            .selections
            .get(MediaKind::Image)
            .as_ref()
            .and_then(|selected| {
                choices
                    .iter()
                    .find(|choice| &choice.selection == selected && choice.kind == MediaKind::Image)
            })
            .is_some_and(|choice| choice.supports_image_edit);
        let image = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.choice_field(cx, theme, "Size", Field::ImageSize, &IMAGE_SIZES, &draft.image.size))
            .child(self.choice_field(cx, theme, "Quality", Field::ImageQuality, &IMAGE_QUALITIES, &draft.image.quality))
            .child(self.choice_field(cx, theme, "Format", Field::ImageFormat, &IMAGE_FORMATS, &draft.image.format))
            .child(self.choice_field(cx, theme, "Background", Field::ImageBackground, &IMAGE_BACKGROUNDS, &draft.image.background))
            .when(supports_image_edit, |image| image.child(note(
                "JPEG can't be transparent. Editing takes one PNG, JPEG or WebP up to 4096px, with an optional PNG mask.",
                theme,
            )));

        let video = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.choice_field(
                cx,
                theme,
                "Size",
                Field::VideoSize,
                &VIDEO_SIZES,
                &draft.video.size,
            ))
            .child(self.choice_field(
                cx,
                theme,
                "Length (seconds)",
                Field::VideoLength,
                &VIDEO_LENGTHS.map(|(label, _)| label),
                video_length_label(draft.video.seconds),
            ))
            .child(note(
                "Automatic lets the model pick. Veo needs 4, 6 or 8 seconds.",
                theme,
            ))
            .child(self.choice_field(
                cx,
                theme,
                "People",
                Field::VideoPeople,
                &VIDEO_PEOPLE.map(|(label, _)| label),
                video_people_label(draft.video.people),
            ));

        let transcription = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(labelled(
                "Language code, like en (blank to detect)",
                input_at(self.language.clone(), theme, 240.),
                theme,
            ))
            .child(self.flag(
                cx,
                theme,
                0,
                draft.transcription.timestamps,
                Flag::Timestamps,
                "Include segment timestamps",
            ))
            .child(note(
                "Dictation only fills in your draft. It never sends a message.",
                theme,
            ));

        let speech = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.choice_field(cx, theme, "Voice", Field::SpeechVoice, &SPEECH_VOICES, &draft.speech.voice))
            .child(self.choice_field(cx, theme, "Audio format", Field::SpeechFormat, &SPEECH_FORMATS, &draft.speech.format))
            .child(labelled(
                "Speech speed (%)",
                input_at(self.speed.clone(), theme, 120.),
                theme,
            ))
            .child(note(
                "Spoken replies are AI-generated. Only WAV plays here; other formats are saved as files. Speech uses the language of the text.",
                theme,
            ));

        let calls = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.choice_field(
                cx,
                theme,
                "Call voice",
                Field::CallVoice,
                &CALL_VOICES,
                &draft.realtime.voice,
            ))
            .child(note(
                "Calls need a model that supports live voice and count toward your usual limits.",
                theme,
            ));

        page = page
            .child(
                card(theme)
                    .child(self.flag(
                        cx,
                        theme,
                        2,
                        draft.privacy.allow_microphone,
                        Flag::Microphone,
                        "Microphone",
                    ))
                    .child(self.flag(
                        cx,
                        theme,
                        3,
                        draft.privacy.autoplay_speech,
                        Flag::Autoplay,
                        "Read replies aloud",
                    )),
            )
            .child(section(
                "Media",
                models.child(self.flag(
                    cx,
                    theme,
                    1,
                    draft.privacy.allow_provider_upload,
                    Flag::ProviderUpload,
                    "Send media to the provider",
                )),
            ));

        let discard = cx.listener(|this, _: &ClickEvent, _, cx| this.discard(cx));
        let save = cx.listener(|this, _: &ClickEvent, _, cx| this.save(cx));
        let reload = cx.listener(|this, _: &ClickEvent, _, cx| this.reload_saved(cx));
        if draft != saved.settings {
            page = page.child(
                div()
                    .mt(px(24.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(theme.line)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        self.message
                            .as_ref()
                            .map_or_else(
                                || note("Unsaved changes", theme),
                                |message| super::layout::alert(message.clone(), theme),
                            )
                            .flex_1(),
                    )
                    .child(outline_button("media-discard", "Discard", theme).on_click(discard))
                    .child(
                        primary_button(
                            "media-save",
                            if self.busy { "Saving…" } else { "Save" },
                            theme,
                        )
                        .on_click(save),
                    ),
            );
        }
        if self.base_revision != saved.revision {
            page = page.child(
                outline_button("media-reload", "Reload saved settings", theme).on_click(reload),
            );
        }
        if let Some(kind) = self.inspecting {
            let body = match kind {
                MediaKind::Image => image,
                MediaKind::Video => video,
                MediaKind::Transcription => transcription,
                MediaKind::Speech => speech,
                MediaKind::Realtime => calls.child(labelled(
                    "Recording limit (seconds)",
                    input_at(self.capture.clone(), theme, 120.),
                    theme,
                )),
            };
            let footer = div().flex().justify_end().child(
                primary_button("media-options-done", "Done", theme).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.inspecting = None;
                        cx.notify();
                    },
                )),
            );
            page = page.child(modal::render(
                kind.label(),
                body,
                footer,
                theme,
                window,
                cx,
                |this, cx| {
                    this.inspecting = None;
                    cx.notify();
                },
            ));
        }
        page
    }
}
