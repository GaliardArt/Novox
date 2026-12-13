use crate::{
    audio::{self, AudioDeviceInfo},
    config::AppConfig,
    midi::{MidiPortInfo, MidiRouter},
    runtime::{RuntimeController, RuntimeStartConfig},
};
use eframe::egui::{
    self, Align, Color32, FontId, Frame, Layout, Margin, RichText, Sense, Stroke, Vec2,
};

const BG: Color32 = Color32::from_rgb(11, 13, 17);
const SURFACE: Color32 = Color32::from_rgb(20, 24, 32);
const ELEVATED: Color32 = Color32::from_rgb(30, 36, 48);
const BORDER: Color32 = Color32::from_rgba_premultiplied(20, 20, 20, 20);
const TEXT: Color32 = Color32::from_rgb(243, 244, 246);
const BODY: Color32 = Color32::from_rgb(209, 213, 219);
const MUTED: Color32 = Color32::from_rgb(156, 163, 175);
const ACCENT: Color32 = Color32::from_rgb(116, 111, 255);
const GREEN: Color32 = Color32::from_rgb(52, 211, 153);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Overview,
    Audio,
    Midi,
    Profiles,
}

pub struct NovoxApp {
    config: AppConfig,
    runtime: RuntimeController,
    page: Page,
    audio_devices: Vec<AudioDeviceInfo>,
    midi_devices: Vec<MidiPortInfo>,
    selected_audio: Option<String>,
    selected_midi: Option<usize>,
    device_message: String,
    last_error: Option<String>,
    active_profile: String,
}

impl NovoxApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_theme(&cc.egui_ctx);
        let config = cc
            .storage
            .and_then(|storage| eframe::get_value(storage, "novox.config"))
            .unwrap_or_default();
        let selected_audio = cc
            .storage
            .and_then(|storage| eframe::get_value(storage, "novox.audio_device"));
        let selected_midi = cc
            .storage
            .and_then(|storage| eframe::get_value(storage, "novox.midi_device"));
        let mut app = Self {
            config,
            runtime: RuntimeController::new(),
            page: Page::Overview,
            audio_devices: Vec::new(),
            midi_devices: Vec::new(),
            selected_audio,
            selected_midi,
            device_message: "Atualize os dispositivos para começar.".into(),
            last_error: None,
            active_profile: "Personalizado".into(),
        };
        app.refresh_devices();
        app
    }

    fn refresh_devices(&mut self) {
        match audio::list_input_devices() {
            Ok(devices) => self.audio_devices = devices,
            Err(error) => self.last_error = Some(error.to_string()),
        }
        match MidiRouter::available_ports("NOVOX") {
            Ok(devices) => self.midi_devices = devices,
            Err(error) => self.last_error = Some(error.to_string()),
        }
        if self
            .selected_audio
            .as_ref()
            .is_some_and(|name| !self.audio_devices.iter().any(|device| &device.name == name))
        {
            self.selected_audio = None;
        }
        if self
            .selected_midi
            .is_some_and(|index| index >= self.midi_devices.len())
        {
            self.selected_midi = None;
        }
        self.device_message = format!(
            "{} entrada(s) de áudio · {} saída(s) MIDI encontradas",
            self.audio_devices.len(),
            self.midi_devices.len()
        );
    }

    fn nav_button(ui: &mut egui::Ui, selected: bool, icon: &str, label: &str) -> bool {
        let fill = if selected {
            ELEVATED
        } else {
            Color32::TRANSPARENT
        };
        let color = if selected { TEXT } else { MUTED };
        let response = ui.add_sized(
            Vec2::new(ui.available_width(), 42.0),
            egui::Button::new(
                RichText::new(format!("{icon}   {label}"))
                    .font(FontId::proportional(14.0))
                    .color(color),
            )
            .fill(fill)
            .stroke(if selected {
                Stroke::new(1.0_f32, BORDER)
            } else {
                Stroke::NONE
            })
            .corner_radius(10.0),
        );
        response.clicked()
    }

    fn section_title(ui: &mut egui::Ui, eyebrow: &str, title: &str, subtitle: &str) {
        ui.label(
            RichText::new(eyebrow.to_uppercase())
                .size(10.0)
                .strong()
                .color(ACCENT),
        );
        ui.add_space(5.0);
        ui.label(RichText::new(title).size(26.0).strong().color(TEXT));
        ui.add_space(4.0);
        ui.label(RichText::new(subtitle).size(13.0).color(MUTED));
        ui.add_space(20.0);
    }

    fn panel<R>(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> R {
        Frame::new()
            .fill(SURFACE)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .corner_radius(14.0)
            .inner_margin(Margin::same(18))
            .show(ui, add_contents)
            .inner
    }

    fn status_dot(ui: &mut egui::Ui, color: Color32, text: &str) {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
            ui.painter().circle_filled(rect.center(), 4.0, color);
            ui.label(RichText::new(text).size(12.0).color(BODY));
        });
    }

    fn overview(&mut self, ui: &mut egui::Ui) {
        Self::section_title(
            ui,
            "CENTRAL DE CONTROLE",
            "Seu som. Seu instrumento.",
            "Configure entradas e saídas para transformar sua voz em expressão MIDI.",
        );
        ui.columns(2, |columns| {
            Self::panel(&mut columns[0], |ui| {
                ui.label(
                    RichText::new("ENTRADA DE ÁUDIO")
                        .size(10.0)
                        .strong()
                        .color(MUTED),
                );
                ui.add_space(12.0);
                ui.label(RichText::new("Microfone").size(20.0).strong().color(TEXT));
                ui.add_space(6.0);
                let name = self
                    .selected_audio
                    .as_deref()
                    .unwrap_or("Dispositivo padrão do sistema");
                ui.label(RichText::new(name).size(12.0).color(BODY));
                ui.add_space(14.0);
                Self::status_dot(
                    ui,
                    if self.audio_devices.is_empty() {
                        MUTED
                    } else {
                        GREEN
                    },
                    if self.audio_devices.is_empty() {
                        "Nenhum dispositivo listado"
                    } else {
                        "Dispositivo disponível"
                    },
                );
                ui.add_space(12.0);
                if ui.button("Configurar áudio  →").clicked() {
                    self.page = Page::Audio;
                }
            });
            Self::panel(&mut columns[1], |ui| {
                ui.label(RichText::new("SAÍDA MIDI").size(10.0).strong().color(MUTED));
                ui.add_space(12.0);
                ui.label(
                    RichText::new("Instrumento virtual")
                        .size(20.0)
                        .strong()
                        .color(TEXT),
                );
                ui.add_space(6.0);
                let name = self
                    .selected_midi
                    .and_then(|index| self.midi_devices.get(index))
                    .map(|port| port.name.as_str())
                    .unwrap_or("Nenhuma saída selecionada");
                ui.label(RichText::new(name).size(12.0).color(BODY));
                ui.add_space(14.0);
                Self::status_dot(
                    ui,
                    if self.midi_devices.is_empty() {
                        MUTED
                    } else {
                        GREEN
                    },
                    if self.midi_devices.is_empty() {
                        "Nenhuma porta MIDI listada"
                    } else {
                        "Porta MIDI disponível"
                    },
                );
                ui.add_space(12.0);
                if ui.button("Configurar MIDI  →").clicked() {
                    self.page = Page::Midi;
                }
            });
        });
        ui.add_space(14.0);
        let snapshot = self.runtime.snapshot();
        let mut start_requested = false;
        let mut stop_requested = false;
        Self::panel(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("MONITORAMENTO EM TEMPO REAL")
                        .size(10.0)
                        .strong()
                        .color(MUTED),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    Self::status_dot(
                        ui,
                        if snapshot.running {
                            GREEN
                        } else {
                            MUTED
                        },
                        if snapshot.running {
                            "Motor ativo"
                        } else {
                            "Motor parado"
                        },
                    );
                });
            });
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("NOTA DETECTADA")
                            .size(10.0)
                            .strong()
                            .color(MUTED),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(snapshot.current_note.as_deref().unwrap_or("—"))
                            .size(36.0)
                            .strong()
                            .color(if snapshot.current_note.is_some() {
                                ACCENT
                            } else {
                                TEXT
                            }),
                    );
                    ui.label(
                        RichText::new(
                            snapshot
                                .frequency_hz
                                .map(|value| format!("{value:.1} Hz"))
                                .unwrap_or_else(|| "Aguardando sinal".into()),
                        )
                        .size(12.0)
                        .monospace()
                        .color(BODY),
                    );
                });
                ui.add_space(36.0);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("NÍVEL DE ENTRADA")
                            .size(10.0)
                            .strong()
                            .color(MUTED),
                    );
                    ui.add_space(8.0);
                    ui.label(RichText::new("RMS").size(10.0).color(MUTED));
                    ui.add(
                        egui::ProgressBar::new(snapshot.rms.clamp(0.0, 1.0))
                            .desired_width(180.0)
                            .show_percentage(),
                    );
                    ui.add_space(6.0);
                    ui.label(RichText::new("Pico").size(10.0).color(MUTED));
                    ui.add(
                        egui::ProgressBar::new(snapshot.peak.clamp(0.0, 1.0))
                            .desired_width(180.0)
                            .show_percentage(),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if snapshot.running {
                        if ui
                            .add_sized([112.0, 40.0], egui::Button::new("■  Parar"))
                            .clicked()
                        {
                            stop_requested = true;
                        }
                    } else if ui
                        .add_enabled(
                            self.selected_midi.is_some(),
                            egui::Button::new("▶  Iniciar").fill(ACCENT),
                        )
                        .clicked()
                    {
                        start_requested = true;
                    }
                });
            });
            ui.add_space(14.0);
            ui.horizontal_wrapped(|ui| {
                Self::status_dot(
                    ui,
                    if snapshot.running { GREEN } else { MUTED },
                    &snapshot.status,
                );
                if let Some(device) = snapshot.audio_device.as_deref() {
                    ui.add_space(12.0);
                    Self::status_dot(ui, GREEN, device);
                }
                if let Some(device) = snapshot.midi_device.as_deref() {
                    ui.add_space(12.0);
                    Self::status_dot(ui, GREEN, device);
                }
            });
            ui.add_space(8.0);
            ui.label(
                RichText::new(format!(
                    "Confiança {:.0}%  ·  Amostras descartadas {}  ·  Erros de áudio {}",
                    snapshot.confidence * 100.0,
                    snapshot.dropped_samples,
                    snapshot.stream_errors
                ))
                .size(11.0)
                .monospace()
                .color(MUTED),
            );
            if !snapshot.running && self.selected_midi.is_none() {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Selecione uma saída MIDI antes de iniciar.")
                        .size(11.0)
                        .color(MUTED),
                );
            }
        });
        if start_requested {
            if let Some(midi_port_index) = self.selected_midi {
                let command = RuntimeStartConfig {
                    app: self.config.clone(),
                    audio_device: self.selected_audio.clone(),
                    midi_port_index,
                };
                if let Err(error) = self.runtime.start(command) {
                    self.last_error = Some(error.to_string());
                } else {
                    self.last_error = None;
                }
            }
        }
        if stop_requested {
            if let Err(error) = self.runtime.stop() {
                self.last_error = Some(error.to_string());
            }
        }
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(&self.device_message).size(11.0).color(MUTED));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("↻  Atualizar dispositivos").clicked() {
                    self.refresh_devices();
                }
            });
        });
    }

    fn audio_page(&mut self, ui: &mut egui::Ui) {
        Self::section_title(
            ui,
            "PREFERÊNCIAS",
            "Áudio",
            "Escolha a entrada e ajuste os parâmetros da captura.",
        );
        Self::panel(ui, |ui| {
            ui.label(
                RichText::new("DISPOSITIVO DE ENTRADA")
                    .size(10.0)
                    .strong()
                    .color(MUTED),
            );
            ui.add_space(8.0);
            egui::ComboBox::from_id_salt("audio_device")
                .width(ui.available_width())
                .selected_text(
                    self.selected_audio
                        .as_deref()
                        .unwrap_or("Padrão do sistema"),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.selected_audio, None, "Padrão do sistema");
                    for device in &self.audio_devices {
                        ui.selectable_value(
                            &mut self.selected_audio,
                            Some(device.name.clone()),
                            &device.name,
                        );
                    }
                });
            if let Some(device) = self.selected_audio.as_ref().and_then(|name| {
                self.audio_devices
                    .iter()
                    .find(|device| &device.name == name)
            }) {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!(
                        "{} canais · {} Hz · {}",
                        device.channels, device.sample_rate_hz, device.sample_format
                    ))
                    .size(11.0)
                    .color(MUTED),
                );
            }
            ui.add_space(18.0);
            ui.separator();
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Taxa de amostragem").color(BODY));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{} kHz", self.config.audio.sample_rate_hz / 1000))
                            .monospace()
                            .color(TEXT),
                    );
                });
            });
            ui.add(
                egui::Slider::new(&mut self.config.audio.sample_rate_hz, 8_000..=192_000)
                    .step_by(1_000.0)
                    .suffix(" Hz"),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Buffer de áudio").color(BODY));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{} frames", self.config.audio.buffer_size_frames))
                            .monospace()
                            .color(TEXT),
                    );
                });
            });
            ui.add(
                egui::Slider::new(&mut self.config.audio.buffer_size_frames, 64..=2048)
                    .step_by(64.0),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Canais de entrada").color(BODY));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(self.config.audio.input_channels.to_string())
                            .monospace()
                            .color(TEXT),
                    );
                });
            });
            ui.add(egui::Slider::new(
                &mut self.config.audio.input_channels,
                1..=8,
            ));
            ui.add_space(12.0);
            ui.label(
                RichText::new(
                    "Buffers menores reduzem a latência, mas exigem mais do processador.",
                )
                .size(11.0)
                .color(MUTED),
            );
        });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.button("↻  Atualizar dispositivos").clicked() {
                self.refresh_devices();
            }
            ui.label(
                RichText::new(format!(
                    "{} entrada(s) encontrada(s)",
                    self.audio_devices.len()
                ))
                .size(11.0)
                .color(MUTED),
            );
        });
    }

    fn midi_page(&mut self, ui: &mut egui::Ui) {
        Self::section_title(
            ui,
            "PREFERÊNCIAS",
            "MIDI",
            "Configure o destino e a resposta expressiva do instrumento.",
        );
        Self::panel(ui, |ui| {
            ui.label(
                RichText::new("PORTA DE SAÍDA")
                    .size(10.0)
                    .strong()
                    .color(MUTED),
            );
            ui.add_space(8.0);
            let selected_label = self
                .selected_midi
                .and_then(|index| self.midi_devices.get(index))
                .map(|port| port.name.as_str())
                .unwrap_or("Selecione uma saída MIDI");
            egui::ComboBox::from_id_salt("midi_device")
                .width(ui.available_width())
                .selected_text(selected_label)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.selected_midi, None, "Nenhuma");
                    for port in &self.midi_devices {
                        ui.selectable_value(&mut self.selected_midi, Some(port.index), &port.name);
                    }
                });
            ui.add_space(18.0);
            ui.separator();
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Canal MIDI").color(BODY));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(self.config.midi.channel.to_string())
                            .monospace()
                            .color(TEXT),
                    );
                });
            });
            ui.add(egui::Slider::new(&mut self.config.midi.channel, 1..=16));
            ui.add_space(12.0);
            ui.checkbox(
                &mut self.config.midi.pitch_bend_enabled,
                RichText::new("Ativar Pitch Bend").color(BODY),
            );
            ui.add_space(8.0);
            ui.add_enabled_ui(self.config.midi.pitch_bend_enabled, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Faixa do Pitch Bend").color(BODY));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!(
                                "±{} semitons",
                                self.config.midi.pitch_bend_range_semitones
                            ))
                            .monospace()
                            .color(TEXT),
                        );
                    });
                });
                ui.add(egui::Slider::new(
                    &mut self.config.midi.pitch_bend_range_semitones,
                    1..=12,
                ));
            });
            ui.add_space(12.0);
            ui.label(RichText::new("A mesma faixa deve estar configurada no instrumento virtual ou sintetizador de destino.").size(11.0).color(MUTED));
        });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.button("↻  Atualizar portas").clicked() {
                self.refresh_devices();
            }
            ui.label(
                RichText::new(format!(
                    "{} saída(s) encontrada(s)",
                    self.midi_devices.len()
                ))
                .size(11.0)
                .color(MUTED),
            );
        });
    }

    fn profiles_page(&mut self, ui: &mut egui::Ui) {
        Self::section_title(
            ui,
            "CONFIGURAÇÃO RÁPIDA",
            "Perfis",
            "Ponto de partida para diferentes fluxos de trabalho.",
        );
        let profiles = [
            (
                "Estúdio",
                "Qualidade e estabilidade para gravação.",
                48_000,
                256,
                2,
            ),
            (
                "Baixa latência",
                "Resposta rápida para tocar ao vivo.",
                48_000,
                128,
                2,
            ),
            (
                "Compatibilidade",
                "Configuração conservadora para sistemas variados.",
                44_100,
                512,
                2,
            ),
        ];
        for (name, description, rate, buffer, bend) in profiles {
            Self::panel(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(name).size(16.0).strong().color(TEXT));
                        ui.label(RichText::new(description).size(11.0).color(MUTED));
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!(
                                "{} kHz  ·  {} frames  ·  Pitch Bend ±{} st",
                                rate / 1000,
                                buffer,
                                bend
                            ))
                            .size(11.0)
                            .monospace()
                            .color(BODY),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Aplicar perfil").clicked() {
                            self.config.audio.sample_rate_hz = rate;
                            self.config.audio.buffer_size_frames = buffer;
                            self.config.midi.pitch_bend_range_semitones = bend;
                            self.active_profile = name.into();
                        }
                    });
                });
            });
            ui.add_space(10.0);
        }
        ui.label(
            RichText::new(format!("Perfil atual: {}", self.active_profile))
                .size(12.0)
                .color(ACCENT),
        );
    }
}

impl eframe::App for NovoxApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let runtime_snapshot = self.runtime.snapshot();
        if let Some(error) = runtime_snapshot.error {
            self.last_error = Some(error);
        }
        if runtime_snapshot.running {
            ctx.request_repaint_after(std::time::Duration::from_millis(33));
        }
        egui::TopBottomPanel::top("topbar")
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(Margin::symmetric(22, 14)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("N").size(20.0).strong().color(ACCENT));
                    ui.label(RichText::new("NOVOX").size(16.0).strong().color(TEXT));
                    ui.label(
                        RichText::new("YOUR VOICE. YOUR INSTRUMENT.")
                            .size(9.0)
                            .strong()
                            .color(MUTED),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        Self::status_dot(ui, GREEN, "Sistema online");
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(format!("v{}", crate::VERSION))
                                .size(10.0)
                                .color(MUTED),
                        );
                    });
                });
            });

        egui::SidePanel::left("sidebar")
            .exact_width(206.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(Margin::symmetric(14, 18)),
            )
            .show(ctx, |ui| {
                ui.add_space(10.0);
                ui.label(RichText::new("WORKSPACE").size(9.0).strong().color(MUTED));
                ui.add_space(12.0);
                if Self::nav_button(ui, self.page == Page::Overview, "◈", "Visão geral") {
                    self.page = Page::Overview;
                }
                if Self::nav_button(ui, self.page == Page::Audio, "⌁", "Áudio") {
                    self.page = Page::Audio;
                }
                if Self::nav_button(ui, self.page == Page::Midi, "♫", "MIDI") {
                    self.page = Page::Midi;
                }
                if Self::nav_button(ui, self.page == Page::Profiles, "▦", "Perfis") {
                    self.page = Page::Profiles;
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new("NOVOX  ·  RUST EDITION")
                            .size(9.0)
                            .color(MUTED),
                    );
                    ui.label(RichText::new("Processamento local").size(10.0).color(BODY));
                });
            });

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(Margin::symmetric(28, 24)),
            )
            .show(ctx, |ui| {
                ui.set_max_width(980.0);
                match self.page {
                    Page::Overview => self.overview(ui),
                    Page::Audio => self.audio_page(ui),
                    Page::Midi => self.midi_page(ui),
                    Page::Profiles => self.profiles_page(ui),
                }
                if let Some(error) = self.last_error.as_ref() {
                    ui.add_space(12.0);
                    Frame::new()
                        .fill(ELEVATED)
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(130, 70, 70)))
                        .corner_radius(10.0)
                        .inner_margin(12.0)
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(error)
                                    .size(11.0)
                                    .color(Color32::from_rgb(252, 165, 165)),
                            );
                        });
                }
            });
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, "novox.config", &self.config);
        eframe::set_value(storage, "novox.audio_device", &self.selected_audio);
        eframe::set_value(storage, "novox.midi_device", &self.selected_midi);
    }
}

fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = ELEVATED;
    visuals.extreme_bg_color = BG;
    visuals.faint_bg_color = SURFACE;
    visuals.widgets.noninteractive.bg_fill = SURFACE;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, BODY);
    visuals.widgets.inactive.bg_fill = ELEVATED;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, BODY);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(42, 49, 64);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT);
    visuals.widgets.active.bg_fill = ACCENT;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, TEXT);
    visuals.selection.bg_fill = ACCENT;
    visuals.selection.stroke = Stroke::new(1.0_f32, TEXT);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.window_corner_radius = 14.0.into();
    visuals.widgets.inactive.corner_radius = 9.0.into();
    visuals.widgets.hovered.corner_radius = 9.0.into();
    visuals.widgets.active.corner_radius = 9.0.into();
    ctx.set_visuals(visuals);
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(10.0, 10.0);
    style.spacing.button_padding = Vec2::new(14.0, 9.0);
    style.visuals.override_text_color = Some(BODY);
    ctx.set_style(style);
}
