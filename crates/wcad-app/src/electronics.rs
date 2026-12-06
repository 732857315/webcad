//! Shared schematic/PCB editor. All edits use the document transaction history.
use crate::{editor::Editor, i18n::Lang};
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use wcad_doc::electronics::{
    Component, ComponentKind, CopperLayer, EdaOperation, Electronics, Net, PinRef, Placement,
    Track, Wire,
};
use wcad_math::DVec2;

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Select,
    Pan,
    Place(ComponentKind),
    Route,
}

struct Routing {
    start: PinRef,
    net: Net,
    points: Vec<DVec2>,
    revision: u64,
}
struct Drag {
    original: Component,
    start: DVec2,
    current: Component,
    revision: u64,
}

/// View-only state; both workspaces edit the same persisted electronics model.
pub struct ElectronicsEditor {
    tool: Tool,
    selected: Option<String>,
    selected_route: Option<(bool, String)>,
    property_draft: Option<Component>,
    property_source: Option<Component>,
    active_net: Option<String>,
    net_name: String,
    net_draft: Option<Net>,
    net_source: Option<Net>,
    routing: Option<Routing>,
    drag: Option<Drag>,
    center: [DVec2; 2],
    scale: [f64; 2],
    fit: [bool; 2],
    last_mode: bool,
    generation: u64,
    layer: CopperLayer,
    width: f64,
    snap: bool,
    grid: f64,
    show_ratsnest: bool,
    status: String,
}

impl Default for ElectronicsEditor {
    fn default() -> Self {
        Self {
            tool: Tool::Select,
            selected: None,
            selected_route: None,
            property_draft: None,
            property_source: None,
            active_net: None,
            net_name: String::new(),
            net_draft: None,
            net_source: None,
            routing: None,
            drag: None,
            center: [DVec2::new(25.0, 20.0); 2],
            scale: [8.0; 2],
            fit: [true; 2],
            last_mode: false,
            generation: 0,
            layer: CopperLayer::Front,
            width: 0.5,
            snap: true,
            grid: 1.0,
            show_ratsnest: true,
            status: String::new(),
        }
    }
}

impl ElectronicsEditor {
    pub fn cancel(&mut self) {
        self.set_tool(Tool::Select);
    }
    pub fn fit(&mut self) {
        self.fit = [true; 2];
    }

    pub fn show(&mut self, ui: &mut egui::Ui, ed: &mut Editor, pcb: bool) {
        let lang = ed.lang;
        if self.generation != ed.document_generation() {
            *self = Self {
                generation: ed.document_generation(),
                ..Self::default()
            };
        }
        if self
            .drag
            .as_ref()
            .is_some_and(|drag| drag.revision != ed.doc.revision())
        {
            self.drag = None;
            self.status = lang
                .pick(
                    "文档已更新，已取消未完成的拖动。",
                    "Document updated; pending drag cancelled.",
                )
                .into();
        }
        if self
            .routing
            .as_ref()
            .is_some_and(|route| route.revision != ed.doc.revision())
        {
            self.routing = None;
            self.status = lang
                .pick(
                    "文档已更新，已取消未完成的连线。",
                    "Document updated; pending route cancelled.",
                )
                .into();
        }
        if self.last_mode != pcb {
            self.routing = None;
            self.drag = None;
            self.grid = if pcb { 0.5 } else { 1.0 };
            self.selected_route = None;
            self.last_mode = pcb;
        }
        self.toolbar(ui, ed, pcb);
        ui.separator();
        if ui.available_width() < 640.0 {
            ui.collapsing(
                lang.pick("属性、检查与演示", "Properties, checks & demo"),
                |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(220.0)
                        .show(ui, |ui| self.inspector(ui, ed, pcb));
                },
            );
        } else {
            egui::Panel::right("electronics_properties")
                .default_size(248.0)
                .min_size(218.0)
                .max_size(340.0)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| self.inspector(ui, ed, pcb));
                });
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong(lang.pick(
                    if pcb { "PCB 布局" } else { "电路原理图" },
                    if pcb { "PCB layout" } else { "Schematic" },
                ));
                ui.weak(format!(
                    "{} {} · {} {}",
                    ed.doc.electronics.components.len(),
                    lang.pick("元件", "components"),
                    ed.doc.electronics.nets.len(),
                    lang.pick("网络", "nets")
                ));
            });
            let bottom = 42.0;
            let size = Vec2::new(
                ui.available_width(),
                (ui.available_height() - bottom).max(80.0),
            );
            let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
            if self.fit[pcb as usize] {
                self.fit_view(rect, &ed.doc.electronics, pcb);
            }
            self.input(ui, &response, rect, ed, pcb);
            self.paint(ui, rect, &ed.doc.electronics, pcb, lang);
            ui.small(lang.pick(
                "滚轮 / 双指缩放 · 平移工具拖动画布 · R 旋转 · Delete 删除 · Esc 取消",
                "Wheel / pinch zoom · Pan tool to move view · R rotate · Delete remove · Esc cancel",
            ));
            if !self.status.is_empty() {
                ui.colored_label(Color32::from_rgb(215, 167, 78), &self.status);
            }
        });
        self.selected = self
            .selected
            .take()
            .filter(|id| ed.doc.electronics.components.contains_key(id));
        self.selected_route = self.selected_route.take().filter(|(mode, id)| {
            if *mode {
                ed.doc.electronics.tracks.contains_key(id)
            } else {
                ed.doc.electronics.wires.contains_key(id)
            }
        });
        ed.electronics_selection = self
            .selected
            .as_ref()
            .map(|id| crate::editor::ElectronicsSelection {
                kind: "component",
                id: id.clone(),
            })
            .or_else(|| {
                self.selected_route
                    .as_ref()
                    .map(|(mode, id)| crate::editor::ElectronicsSelection {
                        kind: if *mode { "track" } else { "wire" },
                        id: id.clone(),
                    })
            });
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, ed: &mut Editor, pcb: bool) {
        let l = ed.lang;
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(
                    self.tool == Tool::Select,
                    l.pick("选择 / 移动", "Select / move"),
                )
                .clicked()
            {
                self.set_tool(Tool::Select);
            }
            if ui
                .selectable_label(self.tool == Tool::Pan, l.pick("平移", "Pan"))
                .clicked()
            {
                self.set_tool(Tool::Pan);
            }
            if ui
                .selectable_label(
                    self.tool == Tool::Route,
                    l.pick(
                        if pcb { "布线" } else { "连线" },
                        if pcb { "Route" } else { "Wire" },
                    ),
                )
                .clicked()
            {
                self.set_tool(Tool::Route);
            }
            ui.separator();
            for (kind, zh, en) in [
                (ComponentKind::Resistor, "电阻", "Resistor"),
                (ComponentKind::Capacitor, "电容", "Capacitor"),
                (ComponentKind::Led, "LED", "LED"),
                (ComponentKind::Connector2, "连接器", "Connector"),
            ] {
                if ui
                    .selectable_label(
                        self.tool == Tool::Place(kind),
                        format!("+ {}", l.pick(zh, en)),
                    )
                    .clicked()
                {
                    self.set_tool(Tool::Place(kind));
                }
            }
            ui.separator();
            if ui.button(l.pick("适合窗口", "Fit")).clicked() {
                self.fit[pcb as usize] = true;
            }
            ui.checkbox(&mut self.snap, l.pick("吸附", "Snap"));
            ui.add(
                egui::DragValue::new(&mut self.grid)
                    .range(0.1..=10.0)
                    .speed(0.1)
                    .suffix(" mm"),
            );
            if pcb {
                egui::ComboBox::from_id_salt("eda_copper")
                    .selected_text(l.pick(
                        if self.layer == CopperLayer::Front {
                            "正面铜"
                        } else {
                            "背面铜"
                        },
                        if self.layer == CopperLayer::Front {
                            "Front copper"
                        } else {
                            "Back copper"
                        },
                    ))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.layer,
                            CopperLayer::Front,
                            l.pick("正面铜", "Front copper"),
                        );
                        ui.selectable_value(
                            &mut self.layer,
                            CopperLayer::Back,
                            l.pick("背面铜", "Back copper"),
                        );
                    });
                ui.label(l.pick("线宽", "Width"));
                ui.add(
                    egui::DragValue::new(&mut self.width)
                        .range(0.1..=5.0)
                        .speed(0.05)
                        .suffix(" mm"),
                );
                ui.checkbox(&mut self.show_ratsnest, l.pick("飞线", "Ratsnest"));
            }
        });
        if self.tool == Tool::Route {
            ui.horizontal_wrapped(|ui| {
                ui.label(l.pick("网络", "Net"));
                let selected = self
                    .active_net
                    .as_ref()
                    .and_then(|id| ed.doc.electronics.nets.get(id))
                    .map(|n| n.name.as_str())
                    .unwrap_or(l.pick("自动 / 新建", "Automatic / new"));
                egui::ComboBox::from_id_salt("eda_net")
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.active_net,
                            None,
                            l.pick("自动 / 新建", "Automatic / new"),
                        );
                        for net in ed.doc.electronics.nets.values() {
                            ui.selectable_value(
                                &mut self.active_net,
                                Some(net.id.clone()),
                                &net.name,
                            );
                        }
                    });
                ui.add(
                    egui::TextEdit::singleline(&mut self.net_name)
                        .desired_width(110.0)
                        .hint_text(l.pick("新网络名称", "New net name")),
                );
                if ui.button(l.pick("创建网络", "Create net")).clicked() {
                    let id = unique_id("net", &ed.doc.electronics.nets);
                    let name = if self.net_name.trim().is_empty() {
                        id.clone()
                    } else {
                        self.net_name.trim().to_string()
                    };
                    if self.commit(
                        ed,
                        "EDA add net",
                        &[EdaOperation::PutNet {
                            net: Net {
                                id: id.clone(),
                                name,
                                pins: vec![],
                            },
                        }],
                    ) {
                        self.active_net = Some(id);
                        self.net_name.clear();
                    }
                }
                ui.weak(l.pick(
                    "点击起点引脚 → 点击拐点 → 点击终点引脚；Esc 取消",
                    "Start pin → bend points → end pin; Esc cancels",
                ));
            });
        }
    }

    fn inspector(&mut self, ui: &mut egui::Ui, ed: &mut Editor, pcb: bool) {
        let l = ed.lang;
        ui.heading(l.pick("属性与检查", "Properties & checks"));
        if let Some(id) = self.selected.clone() {
            if let Some(current) = ed.doc.electronics.components.get(&id).cloned() {
                if self.property_source.as_ref() != Some(&current) {
                    self.property_draft = Some(current.clone());
                    self.property_source = Some(current.clone());
                }
                let mut draft = self.property_draft.clone().unwrap_or(current.clone());
                ui.weak(format!("ID: {}", current.id));
                ui.label(l.pick("位号", "Reference"));
                ui.add_enabled(
                    !current.locked,
                    egui::TextEdit::singleline(&mut draft.reference),
                );
                ui.label(l.pick("数值 / 型号", "Value / part"));
                ui.add_enabled(
                    !current.locked,
                    egui::TextEdit::singleline(&mut draft.value),
                );
                let placement = if pcb {
                    &mut draft.pcb
                } else {
                    &mut draft.schematic
                };
                ui.add_enabled_ui(!current.locked, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("X");
                        ui.add(
                            egui::DragValue::new(&mut placement.position.x)
                                .speed(self.grid)
                                .suffix(" mm"),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label("Y");
                        ui.add(
                            egui::DragValue::new(&mut placement.position.y)
                                .speed(self.grid)
                                .suffix(" mm"),
                        );
                    });
                    let mut degrees = placement.rotation.to_degrees();
                    ui.horizontal(|ui| {
                        ui.label(l.pick("角度", "Angle"));
                        ui.add(egui::DragValue::new(&mut degrees).speed(15.0).suffix("°"));
                    });
                    placement.rotation = degrees.to_radians();
                });
                if ui
                    .checkbox(&mut draft.locked, l.pick("锁定元件", "Lock component"))
                    .changed()
                {
                    let mut lock = current.clone();
                    lock.locked = draft.locked;
                    self.commit(
                        ed,
                        "EDA lock component",
                        &[EdaOperation::PutComponent { component: lock }],
                    );
                }
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !current.locked,
                            egui::Button::new(l.pick("应用属性", "Apply")),
                        )
                        .clicked()
                    {
                        self.update_component(ed, draft.clone(), pcb, "EDA properties");
                    }
                    if ui
                        .add_enabled(
                            !current.locked,
                            egui::Button::new(l.pick("旋转 90°", "Rotate 90°")),
                        )
                        .clicked()
                    {
                        self.rotate(ed, pcb);
                    }
                });
                if ui
                    .add_enabled(
                        !current.locked,
                        egui::Button::new(l.pick("删除元件", "Delete component")),
                    )
                    .clicked()
                {
                    self.delete_selected(ed);
                }
                self.property_draft = Some(draft);
                ui.separator();
                ui.label(l.pick("引脚 / 网络", "Pins / nets"));
                for descriptor in current.kind.pins() {
                    let pin = PinRef {
                        component: id.clone(),
                        pin: descriptor.number.into(),
                    };
                    let net = net_for_pin(&ed.doc.electronics, &pin).map(|n| n.name.clone());
                    ui.horizontal_wrapped(|ui| {
                        ui.small(format!("{} · {}  →  {}", descriptor.number, descriptor.name, net.as_deref().unwrap_or("—")));
                        if ui.add_enabled(!current.locked && net.is_some(), egui::Button::new(l.pick("断开", "Disconnect")).small())
                            .on_hover_text(l.pick("解除引脚的网络归属，同时删除原理图和 PCB 中以此引脚为端点的连线路径；可撤销。", "Remove this pin from its net and delete paths ending on it in both schematic and PCB views. Undo restores both."))
                            .clicked() {
                            self.disconnect_pin(ed, &pin);
                        }
                    });
                }
            } else {
                self.selected = None;
                self.property_draft = None;
                self.property_source = None;
            }
        } else if let Some((route_pcb, id)) = self.selected_route.clone() {
            ui.weak(format!("ID: {id}"));
            if route_pcb {
                if let Some(mut track) = ed.doc.electronics.tracks.get(&id).cloned() {
                    ui.label(l.pick("铜箔走线", "Copper track"));
                    ui.label(format!("{}: {}", l.pick("网络", "Net"), track.net));
                    ui.add(
                        egui::DragValue::new(&mut track.width)
                            .range(0.1..=5.0)
                            .speed(0.05)
                            .suffix(" mm"),
                    );
                    ui.horizontal(|ui| {
                        ui.selectable_value(
                            &mut track.layer,
                            CopperLayer::Front,
                            l.pick("正面", "Front"),
                        );
                        ui.selectable_value(
                            &mut track.layer,
                            CopperLayer::Back,
                            l.pick("背面", "Back"),
                        );
                    });
                    if ed.doc.electronics.tracks.get(&id) != Some(&track) {
                        self.commit(
                            ed,
                            "EDA track properties",
                            &[EdaOperation::PutTrack { track }],
                        );
                    }
                }
            } else {
                ui.label(l.pick("原理图导线", "Schematic wire"));
            }
            if ui
                .button(if route_pcb {
                    l.pick("删除走线", "Delete track")
                } else {
                    l.pick("删除导线路径（保留网络）", "Delete path (keep net)")
                })
                .clicked()
            {
                self.delete_selected(ed);
            }
        } else {
            ui.label(l.pick("选择元件可编辑位号、数值、位置与角度。拖动元件可调整布局。", "Select a component to edit its reference, value, position and angle. Drag to arrange."));
        }
        ui.separator();
        if pcb {
            ui.collapsing(l.pick("板框与规则 (mm)", "Board & rules (mm)"), |ui| {
                let mut board = ed.doc.electronics.board.clone();
                ui.horizontal(|ui| {
                    ui.label(l.pick("宽", "Width"));
                    ui.add(egui::DragValue::new(&mut board.width).range(5.0..=1000.0));
                });
                ui.horizontal(|ui| {
                    ui.label(l.pick("高", "Height"));
                    ui.add(egui::DragValue::new(&mut board.height).range(5.0..=1000.0));
                });
                ui.horizontal(|ui| {
                    ui.label(l.pick("间距", "Clearance"));
                    ui.add(
                        egui::DragValue::new(&mut board.clearance)
                            .speed(0.05)
                            .range(0.05..=5.0),
                    );
                });
                if board != ed.doc.electronics.board {
                    self.commit(
                        ed,
                        "EDA board settings",
                        &[EdaOperation::SetBoard { board }],
                    );
                }
            });
        }
        ui.collapsing(l.pick("元件列表", "Components"), |ui| {
            for component in ed.doc.electronics.components.values() {
                if ui
                    .selectable_label(
                        self.selected.as_ref() == Some(&component.id),
                        format!(
                            "{}  {}{}",
                            component.reference,
                            component.value,
                            if component.locked { " 🔒" } else { "" }
                        ),
                    )
                    .clicked()
                {
                    self.selected = Some(component.id.clone());
                    self.selected_route = None;
                    self.center[pcb as usize] = placement(component, pcb).position;
                }
            }
        });
        ui.collapsing(l.pick("网络列表", "Nets"), |ui| {
            for net in ed.doc.electronics.nets.values() {
                if ui
                    .selectable_label(
                        self.active_net.as_ref() == Some(&net.id),
                        format!(
                            "{} · {} {}",
                            net.name,
                            net.pins.len(),
                            l.pick("引脚", "pins")
                        ),
                    )
                    .clicked()
                {
                    self.active_net = Some(net.id.clone());
                }
            }
        });
        if let Some(current) = self
            .active_net
            .as_ref()
            .and_then(|id| ed.doc.electronics.nets.get(id))
            .cloned()
        {
            if self.net_source.as_ref() != Some(&current) {
                self.net_draft = Some(current.clone());
                self.net_source = Some(current.clone());
            }
            let mut draft = self.net_draft.clone().unwrap_or(current.clone());
            ui.collapsing(l.pick("网络属性", "Net properties"), |ui| {
                ui.weak(format!("ID: {}", current.id));
                ui.label(l.pick("网络名称", "Net name"));
                ui.text_edit_singleline(&mut draft.name);
                if ui
                    .button(l.pick("应用网络名称", "Apply net name"))
                    .clicked()
                {
                    self.commit(
                        ed,
                        "EDA rename net",
                        &[EdaOperation::PutNet { net: draft.clone() }],
                    );
                }
                for pin in &current.pins {
                    let reference = ed
                        .doc
                        .electronics
                        .components
                        .get(&pin.component)
                        .map(|c| c.reference.as_str())
                        .unwrap_or(&pin.component);
                    ui.small(format!("{}:{}", reference, pin.pin));
                }
                if ui
                    .button(l.pick("删除网络及其连线", "Delete net and its routes"))
                    .clicked()
                    && self.commit(
                        ed,
                        "EDA delete net",
                        &[EdaOperation::RemoveNet {
                            id: current.id.clone(),
                        }],
                    )
                {
                    self.active_net = None;
                    self.routing = None;
                }
            });
            self.net_draft = Some(draft);
        }
        let issues = ed.doc.electronics.check_rules();
        ui.separator();
        ui.strong(format!(
            "{} · {}",
            l.pick("电气 / 布局检查", "Electrical / layout checks"),
            issues.len()
        ));
        if issues.is_empty() {
            ui.colored_label(
                Color32::from_rgb(106, 191, 155),
                l.pick("未发现规则问题", "No rule issues"),
            );
        }
        for issue in issues.iter().take(30) {
            let color = if issue.severity == "error" {
                Color32::from_rgb(244, 110, 114)
            } else {
                Color32::from_rgb(213, 173, 96)
            };
            let title = rule_title(&issue.code, l);
            let objects = issue
                .objects
                .iter()
                .map(|id| {
                    if let Some(net) = ed.doc.electronics.nets.get(id) {
                        format!("{} ({})", net.name, id)
                    } else if let Some(component) = ed.doc.electronics.components.get(id) {
                        format!("{} ({})", component.reference, id)
                    } else {
                        id.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let label = if objects.is_empty() {
                title.into()
            } else {
                format!("{title} · {objects}")
            };
            if ui
                .add(egui::Button::new(egui::RichText::new(label).color(color)).wrap())
                .on_hover_text(format!("{}: {}", issue.code, issue.message))
                .clicked()
                && let Some(component) = issue
                    .objects
                    .iter()
                    .find_map(|id| ed.doc.electronics.components.get(id))
            {
                self.selected = Some(component.id.clone());
                self.center[pcb as usize] = placement(component, pcb).position;
            }
        }
        if issues.len() > 30 {
            ui.small(l.pick(
                "更多问题可通过 AI 文档快照查看。",
                "More issues are available in the AI document snapshot.",
            ));
        }
        if ed.doc.electronics.components.is_empty()
            && ed.doc.electronics.nets.is_empty()
            && ed.doc.electronics.wires.is_empty()
            && ed.doc.electronics.tracks.is_empty()
        {
            ui.separator();
            if ui
                .button(l.pick("载入 LED 演示电路", "Load LED demo"))
                .clicked()
            {
                let demo = Electronics::demo();
                ed.doc
                    .transact("EDA demo", |tx| *tx.electronics_mut() = demo);
                self.fit = [true; 2];
                self.status.clear();
            }
        }
    }

    fn set_tool(&mut self, tool: Tool) {
        self.tool = tool;
        self.routing = None;
        self.drag = None;
        self.status.clear();
    }
    fn commit(&mut self, ed: &mut Editor, label: &str, operations: &[EdaOperation]) -> bool {
        match ed.doc.electronics.apply_operations(operations) {
            Ok(next) => {
                ed.doc.transact(label, |tx| *tx.electronics_mut() = next);
                self.status.clear();
                true
            }
            Err(message) => {
                self.status = message;
                false
            }
        }
    }
    fn rotate(&mut self, ed: &mut Editor, pcb: bool) {
        if let Some(mut component) = self
            .selected
            .as_ref()
            .and_then(|id| ed.doc.electronics.components.get(id))
            .cloned()
        {
            let p = if pcb {
                &mut component.pcb
            } else {
                &mut component.schematic
            };
            p.rotation =
                (p.rotation + std::f64::consts::FRAC_PI_2).rem_euclid(std::f64::consts::TAU);
            self.update_component(ed, component, pcb, "EDA rotate");
        }
    }
    fn delete_selected(&mut self, ed: &mut Editor) {
        if let Some(id) = self.selected.clone() {
            if self.commit(
                ed,
                "EDA delete component",
                &[EdaOperation::RemoveComponent { id }],
            ) {
                self.selected = None;
            }
        } else if let Some((pcb, id)) = self.selected_route.clone() {
            let operation = if pcb {
                EdaOperation::RemoveTrack { id }
            } else {
                EdaOperation::RemoveWire { id }
            };
            if self.commit(ed, "EDA delete route", &[operation]) {
                self.selected_route = None;
            }
        }
    }
    fn disconnect_pin(&mut self, ed: &mut Editor, pin: &PinRef) {
        if ed
            .doc
            .electronics
            .components
            .get(&pin.component)
            .is_none_or(|component| component.locked)
        {
            self.status = ed
                .lang
                .pick(
                    "请先解锁元件，再断开引脚。",
                    "Unlock the component before disconnecting a pin.",
                )
                .into();
            return;
        }
        let Some(mut net) = net_for_pin(&ed.doc.electronics, pin).cloned() else {
            return;
        };
        let net_id = net.id.clone();
        net.pins.retain(|member| member != pin);
        let mut operations = vec![EdaOperation::PutNet { net }];
        let ends_on = |points: &[DVec2], position: DVec2| {
            points
                .first()
                .is_some_and(|p| p.distance_squared(position) < 1e-8)
                || points
                    .last()
                    .is_some_and(|p| p.distance_squared(position) < 1e-8)
        };
        if let Some(position) = ed.doc.electronics.pin_position(pin, false) {
            for wire in ed
                .doc
                .electronics
                .wires
                .values()
                .filter(|wire| wire.net == net_id && ends_on(&wire.points, position))
            {
                operations.push(EdaOperation::RemoveWire {
                    id: wire.id.clone(),
                });
            }
        }
        if let Some(position) = ed.doc.electronics.pin_position(pin, true) {
            for track in ed
                .doc
                .electronics
                .tracks
                .values()
                .filter(|track| track.net == net_id && ends_on(&track.points, position))
            {
                operations.push(EdaOperation::RemoveTrack {
                    id: track.id.clone(),
                });
            }
        }
        if self.commit(ed, "EDA disconnect pin", &operations) {
            self.routing = None;
            self.drag = None;
        }
    }

    fn update_component(&mut self, ed: &mut Editor, component: Component, pcb: bool, label: &str) {
        // Resolve every original endpoint once, including rotations that swap the pins.
        let mut after = ed.doc.electronics.clone();
        after
            .components
            .insert(component.id.clone(), component.clone());
        let moves: Vec<_> = component
            .kind
            .pins()
            .iter()
            .filter_map(|descriptor| {
                let pin = PinRef {
                    component: component.id.clone(),
                    pin: descriptor.number.into(),
                };
                Some((
                    ed.doc.electronics.pin_position(&pin, pcb)?,
                    after.pin_position(&pin, pcb)?,
                    net_for_pin(&ed.doc.electronics, &pin)?.id.clone(),
                ))
            })
            .collect();
        let mut operations = vec![EdaOperation::PutComponent { component }];
        if pcb {
            for original in ed.doc.electronics.tracks.values() {
                let mut track = original.clone();
                if move_endpoints(&mut track.points, &moves, &track.net) {
                    operations.push(EdaOperation::PutTrack { track });
                }
            }
        } else {
            for original in ed.doc.electronics.wires.values() {
                let mut wire = original.clone();
                if move_endpoints(&mut wire.points, &moves, &wire.net) {
                    operations.push(EdaOperation::PutWire { wire });
                }
            }
        }
        self.commit(ed, label, &operations);
    }

    fn input(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        rect: Rect,
        ed: &mut Editor,
        pcb: bool,
    ) {
        let index = pcb as usize;
        let hover = response.hover_pos();
        if let Some(touch) = ui
            .input(|i| i.multi_touch())
            .filter(|touch| rect.contains(touch.center_pos))
        {
            let before = self.world(rect, touch.center_pos, pcb);
            self.scale[index] = (self.scale[index] * touch.zoom_delta as f64).clamp(0.000001, 80.0);
            self.center[index] += before - self.world(rect, touch.center_pos, pcb);
            self.center[index] -= DVec2::new(
                touch.translation_delta.x as f64,
                -touch.translation_delta.y as f64,
            ) / self.scale[index];
            self.drag = None;
            return;
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0
                && let Some(pos) = hover
            {
                let before = self.world(rect, pos, pcb);
                self.scale[index] =
                    (self.scale[index] * (scroll as f64 * 0.002).exp()).clamp(0.000001, 80.0);
                self.center[index] += before - self.world(rect, pos, pcb);
            }
        }
        if response.dragged_by(egui::PointerButton::Middle)
            || response.dragged_by(egui::PointerButton::Secondary)
            || (self.tool == Tool::Pan && response.dragged_by(egui::PointerButton::Primary))
        {
            let delta = ui.input(|i| i.pointer.delta());
            self.center[index] -= DVec2::new(delta.x as f64, -(delta.y as f64)) / self.scale[index];
        }
        if !ui.ctx().egui_wants_keyboard_input() {
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.set_tool(Tool::Select);
            }
            if ui.input(|i| i.key_pressed(egui::Key::R)) {
                self.rotate(ed, pcb);
            }
            if ui.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace))
            {
                self.delete_selected(ed);
            }
        }
        if self.tool == Tool::Select
            && response.drag_started_by(egui::PointerButton::Primary)
            && let Some(pos) = ui.input(|i| i.pointer.press_origin())
        {
            let start = self.world(rect, pos, pcb);
            if let Some(component) =
                hit_component(&ed.doc.electronics, start, pcb, self.scale[index])
            {
                self.selected = Some(component.id.clone());
                self.selected_route = None;
                if !component.locked {
                    self.drag = Some(Drag {
                        original: component.clone(),
                        current: component.clone(),
                        start,
                        revision: ed.doc.revision(),
                    });
                }
            }
        }
        if response.dragged_by(egui::PointerButton::Primary)
            && let Some(pos) = response.interact_pointer_pos()
        {
            let world = self.world(rect, pos, pcb);
            if let Some(drag) = &mut self.drag {
                let mut position = placement(&drag.original, pcb).position + world - drag.start;
                if self.snap {
                    position = (position / self.grid).round() * self.grid;
                }
                let p = if pcb {
                    &mut drag.current.pcb
                } else {
                    &mut drag.current.schematic
                };
                p.position = position;
            }
        }
        if response.drag_stopped_by(egui::PointerButton::Primary)
            && let Some(drag) = self.drag.take()
            && drag.revision == ed.doc.revision()
            && drag.current != drag.original
        {
            self.update_component(ed, drag.current, pcb, "EDA move component");
        }
        if response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let raw = self.world(rect, pos, pcb);
            let world = self.snapped(raw);
            match self.tool {
                Tool::Pan => {}
                Tool::Select => {
                    self.selected = hit_component(&ed.doc.electronics, raw, pcb, self.scale[index])
                        .map(|c| c.id.clone());
                    self.selected_route = if self.selected.is_none() {
                        hit_route(&ed.doc.electronics, raw, pcb, 6.0 / self.scale[index])
                            .map(|id| (pcb, id))
                    } else {
                        None
                    };
                }
                Tool::Place(kind) => self.add_component(ed, kind, world, pcb),
                Tool::Route => {
                    if let Some(pin) =
                        hit_pin(&ed.doc.electronics, raw, pcb, 10.0 / self.scale[index])
                    {
                        self.route_pin(ed, pin, pcb);
                    } else if let Some(route) = &mut self.routing {
                        if route
                            .points
                            .last()
                            .is_none_or(|p| p.distance_squared(world) > 1e-8)
                        {
                            route.points.push(world);
                        }
                    } else {
                        self.status = ed
                            .lang
                            .pick(
                                "请从元件引脚开始连线。",
                                "Start a route on a component pin.",
                            )
                            .into();
                    }
                }
            }
        }
    }

    fn add_component(&mut self, ed: &mut Editor, kind: ComponentKind, position: DVec2, pcb: bool) {
        let id = unique_id("component", &ed.doc.electronics.components);
        let prefix = match kind {
            ComponentKind::Resistor => "R",
            ComponentKind::Capacitor => "C",
            ComponentKind::Led => "D",
            ComponentKind::Connector2 => "J",
        };
        let reference = (1..)
            .map(|n| format!("{prefix}{n}"))
            .find(|r| {
                ed.doc
                    .electronics
                    .components
                    .values()
                    .all(|c| c.reference != *r)
            })
            .unwrap();
        let other = DVec2::new(
            15.0 + (ed.doc.electronics.components.len() % 5) as f64 * 15.0,
            15.0 + (ed.doc.electronics.components.len() / 5) as f64 * 15.0,
        );
        let component = Component {
            id: id.clone(),
            reference,
            value: match kind {
                ComponentKind::Resistor => "1k",
                ComponentKind::Capacitor => "100nF",
                ComponentKind::Led => "LED",
                ComponentKind::Connector2 => "2-pin",
            }
            .into(),
            kind,
            schematic: Placement {
                position: if pcb { other } else { position },
                rotation: 0.0,
            },
            pcb: Placement {
                position: if pcb { position } else { other },
                rotation: 0.0,
            },
            locked: false,
        };
        if self.commit(
            ed,
            "EDA place component",
            &[EdaOperation::PutComponent { component }],
        ) {
            self.selected = Some(id);
            self.selected_route = None;
        }
    }

    fn route_pin(&mut self, ed: &mut Editor, pin: PinRef, pcb: bool) {
        if self
            .routing
            .as_ref()
            .is_some_and(|route| route.revision != ed.doc.revision())
        {
            self.routing = None;
            self.status = ed
                .lang
                .pick(
                    "文档已更新，请重新选择起点引脚。",
                    "Document updated; select the start pin again.",
                )
                .into();
            return;
        }
        let Some(point) = ed.doc.electronics.pin_position(&pin, pcb) else {
            return;
        };
        if let Some(mut routing) = self.routing.take() {
            if routing.start == pin {
                self.routing = Some(routing);
                return;
            }
            if let Some(existing) = net_for_pin(&ed.doc.electronics, &pin)
                && existing.id != routing.net.id
            {
                self.status = ed
                    .lang
                    .pick(
                        "此引脚已属于其他网络，不能短接。",
                        "This pin belongs to another net; joining would create a short.",
                    )
                    .into();
                self.routing = Some(routing);
                return;
            }
            if !routing.net.pins.contains(&pin) {
                routing.net.pins.push(pin);
            }
            if routing.points.len() == 1 {
                let first = routing.points[0];
                let corner = DVec2::new(point.x, first.y);
                if corner.distance_squared(first) > 1e-8 && corner.distance_squared(point) > 1e-8 {
                    routing.points.push(corner);
                }
            }
            if routing
                .points
                .last()
                .is_none_or(|p| p.distance_squared(point) > 1e-8)
            {
                routing.points.push(point);
            }
            if routing.points.len() < 2 {
                self.routing = Some(routing);
                return;
            }
            let net_id = routing.net.id.clone();
            let route = if pcb {
                EdaOperation::PutTrack {
                    track: Track {
                        id: unique_id("track", &ed.doc.electronics.tracks),
                        net: net_id.clone(),
                        layer: self.layer,
                        width: self.width,
                        points: routing.points,
                    },
                }
            } else {
                EdaOperation::PutWire {
                    wire: Wire {
                        id: unique_id("wire", &ed.doc.electronics.wires),
                        net: net_id.clone(),
                        points: routing.points,
                    },
                }
            };
            if self.commit(
                ed,
                "EDA connect pins",
                &[EdaOperation::PutNet { net: routing.net }, route],
            ) {
                self.active_net = Some(net_id);
            }
        } else {
            let net = net_for_pin(&ed.doc.electronics, &pin)
                .cloned()
                .or_else(|| {
                    self.active_net
                        .as_ref()
                        .and_then(|id| ed.doc.electronics.nets.get(id))
                        .cloned()
                })
                .unwrap_or_else(|| {
                    let id = unique_id("net", &ed.doc.electronics.nets);
                    Net {
                        name: id.clone(),
                        id,
                        pins: vec![],
                    }
                });
            let mut net = net;
            if !net.pins.contains(&pin) {
                net.pins.push(pin.clone());
            }
            self.active_net = Some(net.id.clone());
            self.routing = Some(Routing {
                start: pin,
                net,
                points: vec![point],
                revision: ed.doc.revision(),
            });
            self.status.clear();
        }
    }

    fn snapped(&self, world: DVec2) -> DVec2 {
        if self.snap {
            (world / self.grid).round() * self.grid
        } else {
            world
        }
    }
    fn world(&self, rect: Rect, pos: Pos2, pcb: bool) -> DVec2 {
        self.center[pcb as usize]
            + DVec2::new(
                (pos.x - rect.center().x) as f64,
                (rect.center().y - pos.y) as f64,
            ) / self.scale[pcb as usize]
    }
    fn screen(&self, rect: Rect, world: DVec2, pcb: bool) -> Pos2 {
        let delta = (world - self.center[pcb as usize]) * self.scale[pcb as usize];
        rect.center() + Vec2::new(delta.x as f32, -delta.y as f32)
    }
    fn fit_view(&mut self, rect: Rect, model: &Electronics, pcb: bool) {
        let (mut min, mut max) = if pcb {
            (
                DVec2::ZERO,
                DVec2::new(model.board.width, model.board.height),
            )
        } else {
            (DVec2::splat(f64::INFINITY), DVec2::splat(f64::NEG_INFINITY))
        };
        for c in model.components.values() {
            let p = placement(c, pcb).position;
            min = min.min(p - DVec2::splat(10.0));
            max = max.max(p + DVec2::splat(10.0));
        }
        // Routes can extend beyond every component, e.g. a return wire below a circuit.
        let paths: Vec<_> = if pcb {
            model
                .tracks
                .values()
                .map(|track| (&track.points, track.width * 0.5 + 2.0))
                .collect()
        } else {
            model
                .wires
                .values()
                .map(|wire| (&wire.points, 2.0))
                .collect()
        };
        for (points, margin) in paths {
            for point in points {
                min = min.min(*point - DVec2::splat(margin));
                max = max.max(*point + DVec2::splat(margin));
            }
        }
        if !min.is_finite() || !max.is_finite() {
            min = DVec2::ZERO;
            max = DVec2::new(50.0, 40.0);
        }
        self.center[pcb as usize] = (min + max) * 0.5;
        let size = (max - min).max(DVec2::splat(20.0));
        self.scale[pcb as usize] = ((rect.width() as f64 - 50.0) / size.x)
            .min((rect.height() as f64 - 50.0) / size.y)
            .clamp(0.000001, 30.0);
        self.fit[pcb as usize] = false;
    }

    fn paint(&self, ui: &egui::Ui, rect: Rect, model: &Electronics, pcb: bool, lang: Lang) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 6.0, Color32::from_rgb(18, 24, 32));
        let to_screen = |p| self.screen(rect, p, pcb);
        if pcb {
            let board = Rect::from_two_pos(
                to_screen(DVec2::ZERO),
                to_screen(DVec2::new(model.board.width, model.board.height)),
            );
            painter.rect_filled(board, 2.0, Color32::from_rgb(22, 48, 43));
            painter.rect_stroke(
                board,
                2.0,
                Stroke::new(2.0, Color32::from_rgb(189, 160, 83)),
                StrokeKind::Middle,
            );
            painter.text(
                board.left_top() + Vec2::new(8.0, 8.0),
                Align2::LEFT_TOP,
                format!("{:.1} × {:.1} mm", model.board.width, model.board.height),
                FontId::monospace(11.0),
                Color32::from_rgb(145, 167, 146),
            );
        }
        let scale = self.scale[pcb as usize];
        let mut spacing = self.grid;
        while spacing * scale < 12.0 {
            spacing *= 2.0;
        }
        let min = self.world(rect, rect.left_bottom(), pcb);
        let max = self.world(rect, rect.right_top(), pcb);
        for ix in (min.x / spacing).floor() as i64..=(max.x / spacing).ceil() as i64 {
            for iy in (min.y / spacing).floor() as i64..=(max.y / spacing).ceil() as i64 {
                let pos = to_screen(DVec2::new(ix as f64 * spacing, iy as f64 * spacing));
                painter.circle_filled(pos, 0.7, Color32::from_rgb(57, 67, 77));
            }
        }
        if pcb && self.show_ratsnest {
            let unrouted: std::collections::BTreeSet<_> = model
                .check_rules()
                .into_iter()
                .filter(|issue| issue.code == "unrouted_net")
                .flat_map(|issue| issue.objects)
                .collect();
            for net in model.nets.values().filter(|net| unrouted.contains(&net.id)) {
                let points: Vec<_> = net
                    .pins
                    .iter()
                    .filter_map(|p| model.pin_position(p, true))
                    .collect();
                for pair in points.windows(2) {
                    let active = self.active_net.as_ref() == Some(&net.id);
                    painter.line_segment(
                        [to_screen(pair[0]), to_screen(pair[1])],
                        Stroke::new(
                            if active { 1.5 } else { 0.8 },
                            if active {
                                Color32::from_rgb(241, 208, 100)
                            } else {
                                Color32::from_rgba_unmultiplied(171, 189, 133, 100)
                            },
                        ),
                    );
                }
            }
        }
        if pcb {
            for track in model.tracks.values() {
                let selected = self
                    .selected_route
                    .as_ref()
                    .is_some_and(|(mode, id)| *mode && id == &track.id);
                let color = if selected {
                    Color32::WHITE
                } else if track.layer == CopperLayer::Front {
                    Color32::from_rgb(227, 112, 104)
                } else {
                    Color32::from_rgb(94, 153, 230)
                };
                for pair in track.points.windows(2) {
                    painter.line_segment(
                        [to_screen(pair[0]), to_screen(pair[1])],
                        Stroke::new((track.width * scale) as f32, color),
                    );
                }
            }
        } else {
            for wire in model.wires.values() {
                let selected = self
                    .selected_route
                    .as_ref()
                    .is_some_and(|(mode, id)| !*mode && id == &wire.id);
                let color = if selected {
                    Color32::WHITE
                } else if self.active_net.as_ref() == Some(&wire.net) {
                    Color32::from_rgb(246, 207, 107)
                } else {
                    Color32::from_rgb(102, 193, 165)
                };
                for pair in wire.points.windows(2) {
                    painter.line_segment(
                        [to_screen(pair[0]), to_screen(pair[1])],
                        Stroke::new(2.0, color),
                    );
                }
            }
        }
        for original in model.components.values() {
            let component = self
                .drag
                .as_ref()
                .filter(|d| d.current.id == original.id)
                .map(|d| &d.current)
                .unwrap_or(original);
            self.paint_component(
                &painter,
                rect,
                component,
                pcb,
                self.selected.as_ref() == Some(&component.id),
                false,
            );
        }
        if let Some(pos) = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|p| rect.contains(*p))
        {
            let raw = self.world(rect, pos, pcb);
            if self.tool == Tool::Route
                && let Some(pin) = hit_pin(model, raw, pcb, 10.0 / scale)
                && let Some(point) = model.pin_position(&pin, pcb)
            {
                painter.circle_stroke(
                    to_screen(point),
                    8.0,
                    Stroke::new(2.0, Color32::from_rgb(255, 216, 110)),
                );
                if let Some(component) = model.components.get(&pin.component) {
                    painter.text(
                        to_screen(point) + Vec2::new(12.0, -12.0),
                        Align2::LEFT_BOTTOM,
                        format!("{}:{}", component.reference, pin.pin),
                        FontId::monospace(12.0),
                        Color32::WHITE,
                    );
                }
            }
            if let Some(routing) = &self.routing {
                let mut points = routing.points.clone();
                let end = hit_pin(model, raw, pcb, 10.0 / scale)
                    .and_then(|p| model.pin_position(&p, pcb))
                    .unwrap_or(self.snapped(raw));
                if points.len() == 1 {
                    let start = points[0];
                    points.push(DVec2::new(end.x, start.y));
                }
                points.push(end);
                for pair in points.windows(2) {
                    painter.line_segment(
                        [to_screen(pair[0]), to_screen(pair[1])],
                        Stroke::new(
                            if pcb {
                                (self.width * scale) as f32
                            } else {
                                2.0
                            },
                            Color32::from_rgb(253, 211, 110),
                        ),
                    );
                }
            }
            if let Tool::Place(kind) = self.tool {
                let ghost = Component {
                    id: String::new(),
                    reference: "+".into(),
                    value: String::new(),
                    kind,
                    schematic: Placement {
                        position: self.snapped(raw),
                        rotation: 0.0,
                    },
                    pcb: Placement {
                        position: self.snapped(raw),
                        rotation: 0.0,
                    },
                    locked: false,
                };
                self.paint_component(&painter, rect, &ghost, pcb, true, true);
            }
            let point = self.snapped(raw);
            painter.text(
                rect.right_bottom() - Vec2::new(10.0, 10.0),
                Align2::RIGHT_BOTTOM,
                format!("X {:.2}   Y {:.2} mm", point.x, point.y),
                FontId::monospace(11.0),
                Color32::from_rgb(154, 167, 181),
            );
        }
        if model.components.is_empty() {
            painter.text(
                rect.center() - Vec2::new(0.0, 20.0),
                Align2::CENTER_CENTER,
                lang.pick("从上方工具栏放置元件", "Place a component from the toolbar"),
                FontId::proportional(20.0),
                Color32::from_rgb(185, 197, 211),
            );
            painter.text(
                rect.center() + Vec2::new(0.0, 12.0),
                Align2::CENTER_CENTER,
                lang.pick(
                    "或在右侧载入 LED 演示电路",
                    "Or load the LED demo from the inspector",
                ),
                FontId::proportional(13.0),
                Color32::from_rgb(130, 145, 161),
            );
        }
    }

    fn paint_component(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        component: &Component,
        pcb: bool,
        selected: bool,
        ghost: bool,
    ) {
        let placement = placement(component, pcb);
        let scale = self.scale[pcb as usize];
        let point = |x: f64, y: f64| {
            self.screen(
                rect,
                placement.position + rotate(DVec2::new(x, y), placement.rotation),
                pcb,
            )
        };
        let color = if selected {
            Color32::from_rgb(255, 218, 123)
        } else {
            Color32::from_rgb(207, 220, 235)
        };
        let stroke = Stroke::new(if selected { 2.2 } else { 1.7 }, color);
        let line = |a: (f64, f64), b: (f64, f64)| {
            painter.line_segment([point(a.0, a.1), point(b.0, b.1)], stroke);
        };
        let outline = |x: f64, y: f64| {
            for (a, b) in [
                ((-x, -y), (x, -y)),
                ((x, -y), (x, y)),
                ((x, y), (-x, y)),
                ((-x, y), (-x, -y)),
            ] {
                line(a, b);
            }
        };
        if selected {
            painter.circle_stroke(
                point(0.0, 0.0),
                (if pcb { 4.5 } else { 6.5 }) * scale as f32,
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(252, 205, 103, 100)),
            );
        }
        if pcb {
            match component.kind {
                ComponentKind::Resistor => outline(1.8, 0.85),
                ComponentKind::Capacitor => outline(1.7, 1.7),
                ComponentKind::Led => {
                    painter.circle_stroke(point(0.0, 0.0), 1.6 * scale as f32, stroke);
                    line((-1.2, -1.1), (-1.2, 1.1));
                }
                ComponentKind::Connector2 => outline(2.8, 1.6),
            }
            for pin in component.kind.pins() {
                let position = point(pin.pcb.x, pin.pcb.y);
                let pad_color = if ghost {
                    Color32::from_rgb(193, 175, 104)
                } else {
                    Color32::from_rgb(218, 175, 87)
                };
                painter.circle_filled(position, 0.75 * scale as f32, pad_color);
                if pin.number == "1" {
                    painter.rect_stroke(
                        Rect::from_center_size(position, Vec2::splat(1.9 * scale as f32)),
                        0.0,
                        Stroke::new(1.0, color),
                        StrokeKind::Middle,
                    );
                }
                painter.circle_filled(
                    position,
                    (0.35 * scale as f32).max(1.2),
                    Color32::from_rgb(18, 24, 32),
                );
                if scale >= 10.0 {
                    painter.text(
                        position + Vec2::new(0.0, 10.0),
                        Align2::CENTER_TOP,
                        pin.number,
                        FontId::monospace(9.0),
                        color,
                    );
                }
            }
        } else {
            match component.kind {
                ComponentKind::Resistor => {
                    line((-5.0, 0.0), (-3.0, 0.0));
                    outline(3.0, 1.2);
                    line((3.0, 0.0), (5.0, 0.0));
                }
                ComponentKind::Capacitor => {
                    line((-5.0, 0.0), (-0.7, 0.0));
                    line((-0.7, -2.0), (-0.7, 2.0));
                    line((0.7, -2.0), (0.7, 2.0));
                    line((0.7, 0.0), (5.0, 0.0));
                }
                ComponentKind::Led => {
                    line((-5.0, 0.0), (-1.5, 0.0));
                    line((-1.5, -1.8), (-1.5, 1.8));
                    line((-1.5, 1.8), (1.5, 0.0));
                    line((1.5, 0.0), (-1.5, -1.8));
                    line((1.5, -1.8), (1.5, 1.8));
                    line((1.5, 0.0), (5.0, 0.0));
                    line((0.0, 2.3), (1.5, 3.8));
                    line((1.2, 2.3), (2.7, 3.8));
                    line((1.5, 3.8), (0.7, 3.6));
                    line((2.7, 3.8), (1.9, 3.6));
                }
                ComponentKind::Connector2 => {
                    outline(2.8, 2.0);
                    line((-5.0, 0.0), (-1.0, 0.0));
                    line((1.0, 0.0), (5.0, 0.0));
                    painter.circle_stroke(point(-1.0, 0.0), 0.45 * scale as f32, stroke);
                    painter.circle_stroke(point(1.0, 0.0), 0.45 * scale as f32, stroke);
                }
            }
            for pin in component.kind.pins() {
                let pos = point(pin.schematic.x, pin.schematic.y);
                painter.circle_filled(pos, 3.2, Color32::from_rgb(103, 204, 175));
                painter.text(
                    pos + Vec2::new(0.0, 5.0),
                    Align2::CENTER_TOP,
                    pin.number,
                    FontId::monospace(9.0),
                    Color32::from_rgb(124, 145, 167),
                );
            }
        }
        let center = self.screen(rect, placement.position, pcb);
        painter.text(
            center - Vec2::new(0.0, if pcb { 3.2 } else { 4.8 } * scale as f32),
            Align2::CENTER_BOTTOM,
            &component.reference,
            FontId::proportional(12.0),
            color,
        );
        if !pcb {
            painter.text(
                center + Vec2::new(0.0, 2.8 * scale as f32),
                Align2::CENTER_TOP,
                &component.value,
                FontId::proportional(11.0),
                Color32::from_rgb(151, 167, 187),
            );
        }
    }
}

fn rule_title(code: &str, lang: Lang) -> &str {
    match code {
        "invalid_model" => lang.pick("文档结构无效", "Invalid document"),
        "unconnected_pin" => lang.pick("引脚尚未连接网络", "Pin has no net"),
        "pad_board_edge" => lang.pick("焊盘距板边过近", "Pad near board edge"),
        "single_pin_net" => lang.pick("网络不足两个引脚", "Net needs two pins"),
        "unrouted_net" => lang.pick("PCB 尚未完成布线", "PCB routing incomplete"),
        "dangling_wire" => lang.pick("原理图导线端点悬空", "Disconnected wire endpoint"),
        "track_board_edge" => lang.pick("走线距板边过近", "Track near board edge"),
        "track_clearance" => lang.pick("不同网络的走线间距不足", "Track clearance too small"),
        "track_pad_clearance" => {
            lang.pick("走线与异网焊盘间距不足", "Track to pad clearance too small")
        }
        "pad_clearance" => lang.pick("焊盘间距不足", "Pad clearance too small"),
        _ => code,
    }
}

fn placement(component: &Component, pcb: bool) -> &Placement {
    if pcb {
        &component.pcb
    } else {
        &component.schematic
    }
}
fn rotate(p: DVec2, angle: f64) -> DVec2 {
    let (s, c) = angle.sin_cos();
    DVec2::new(p.x * c - p.y * s, p.x * s + p.y * c)
}
fn unique_id<T>(prefix: &str, map: &std::collections::BTreeMap<String, T>) -> String {
    (1..)
        .map(|n| format!("{prefix}_{n}"))
        .find(|id| !map.contains_key(id))
        .unwrap()
}
fn net_for_pin<'a>(model: &'a Electronics, pin: &PinRef) -> Option<&'a Net> {
    model.nets.values().find(|net| net.pins.contains(pin))
}
fn hit_pin(model: &Electronics, point: DVec2, pcb: bool, tolerance: f64) -> Option<PinRef> {
    model
        .components
        .values()
        .flat_map(|c| {
            c.kind.pins().iter().map(move |p| PinRef {
                component: c.id.clone(),
                pin: p.number.into(),
            })
        })
        .filter_map(|pin| {
            model
                .pin_position(&pin, pcb)
                .map(|p| (pin, p.distance(point)))
        })
        .filter(|(_, distance)| *distance <= tolerance)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(pin, _)| pin)
}
fn hit_component(model: &Electronics, point: DVec2, pcb: bool, scale: f64) -> Option<&Component> {
    model
        .components
        .values()
        .filter(|component| {
            let p = placement(component, pcb);
            let local = rotate(point - p.position, -p.rotation);
            local.x.abs() <= if pcb { 3.6 } else { 5.5 }
                && local.y.abs() <= (if pcb { 2.0f64 } else { 2.5f64 }).max(6.0 / scale)
        })
        .min_by(|a, b| {
            placement(a, pcb)
                .position
                .distance_squared(point)
                .total_cmp(&placement(b, pcb).position.distance_squared(point))
        })
}
fn hit_route(model: &Electronics, point: DVec2, pcb: bool, tolerance: f64) -> Option<String> {
    let paths: Vec<(&String, &Vec<DVec2>)> = if pcb {
        model.tracks.values().map(|t| (&t.id, &t.points)).collect()
    } else {
        model.wires.values().map(|w| (&w.id, &w.points)).collect()
    };
    paths
        .into_iter()
        .filter_map(|(id, points)| {
            points
                .windows(2)
                .map(|p| segment_distance(point, p[0], p[1]))
                .min_by(f64::total_cmp)
                .map(|d| (id, d))
        })
        .filter(|(_, d)| *d <= tolerance)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id.clone())
}
fn segment_distance(p: DVec2, a: DVec2, b: DVec2) -> f64 {
    let delta = b - a;
    let t = if delta.length_squared() > 1e-12 {
        ((p - a).dot(delta) / delta.length_squared()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.distance(a + delta * t)
}
fn move_endpoints(points: &mut [DVec2], moves: &[(DVec2, DVec2, String)], net: &str) -> bool {
    if points.len() < 2 {
        return false;
    }
    let mut changed = false;
    for index in [0, points.len() - 1] {
        let original = points[index];
        if let Some((_, new, _)) = moves
            .iter()
            .find(|(old, _, pin_net)| pin_net == net && old.distance_squared(original) < 1e-8)
            && original.distance_squared(*new) > 1e-12
        {
            points[index] = *new;
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> Editor {
        let mut ed = crate::testing::Harness::new().ed;
        ed.doc
            .transact("demo", |tx| *tx.electronics_mut() = Electronics::demo());
        ed
    }
    fn pin(component: &str, pin: &str) -> PinRef {
        PinRef {
            component: component.into(),
            pin: pin.into(),
        }
    }

    #[test]
    fn real_pointer_events_place_drag_rotate_delete_and_undo_through_app() {
        use crate::testing::{run_app_frame_with, run_app_frames};
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let mut app = crate::WebCadApp::with_store(Box::new(crate::platform::MemStore::default()));
        app.settings.lang = Lang::En;
        app.workspace = crate::editor::Workspace::Schematic;
        let size = egui::vec2(1280.0, 850.0);
        let output = run_app_frames(&mut app, &ctx, 3, size);
        let add = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == "+ Resistor" => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("resistor button must be reachable");
        let canvas = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == Color32::from_rgb(18, 24, 32) => {
                    Some(rect.rect)
                }
                _ => None,
            })
            .max_by(|a, b| a.area().total_cmp(&b.area()))
            .expect("canvas must be painted");
        let pointer = |position: Pos2, pressed: bool| {
            vec![
                egui::Event::PointerMoved(position),
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        for position in [add, canvas.center()] {
            for pressed in [true, false] {
                run_app_frame_with(&mut app, &ctx, size, pointer(position, pressed));
            }
        }
        assert_eq!(
            app.ed.doc.electronics.components.len(),
            1,
            "canvas click should place one resistor"
        );
        let id = app
            .ed
            .doc
            .electronics
            .components
            .keys()
            .next()
            .unwrap()
            .clone();
        let key = |key: egui::Key, modifiers: egui::Modifiers| {
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }]
        };
        run_app_frame_with(
            &mut app,
            &ctx,
            size,
            key(egui::Key::Escape, egui::Modifiers::NONE),
        );
        let output = run_app_frames(&mut app, &ctx, 2, size);
        let center = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Circle(circle)
                    if circle.stroke.color
                        == Color32::from_rgba_unmultiplied(252, 205, 103, 100) =>
                {
                    Some(circle.center)
                }
                _ => None,
            })
            .expect("selected component should have a selection ring");
        let before = app.ed.doc.electronics.components[&id].schematic.position;
        let end = center + egui::vec2(80.0, -40.0);
        run_app_frame_with(&mut app, &ctx, size, pointer(center, true));
        run_app_frame_with(&mut app, &ctx, size, vec![egui::Event::PointerMoved(end)]);
        assert_eq!(
            app.ed.doc.electronics.components[&id].schematic.position, before,
            "drag preview must not create intermediate undo entries"
        );
        run_app_frame_with(&mut app, &ctx, size, pointer(end, false));
        let moved = app.ed.doc.electronics.components[&id].schematic.position;
        assert!(
            moved.x > before.x && moved.y > before.y,
            "drag should move in model coordinates"
        );
        assert_eq!(moved, moved.round(), "drag should respect grid snapping");
        run_app_frame_with(
            &mut app,
            &ctx,
            size,
            key(egui::Key::R, egui::Modifiers::NONE),
        );
        assert!(
            (app.ed.doc.electronics.components[&id].schematic.rotation
                - std::f64::consts::FRAC_PI_2)
                .abs()
                < 1e-8
        );
        assert!(
            app.ed.doc.drawing.entities.is_empty(),
            "R must not start a CAD command in the electronics workspace"
        );
        run_app_frame_with(
            &mut app,
            &ctx,
            size,
            key(egui::Key::Delete, egui::Modifiers::NONE),
        );
        assert!(app.ed.doc.electronics.components.is_empty());
        run_app_frame_with(
            &mut app,
            &ctx,
            size,
            key(egui::Key::Z, egui::Modifiers::COMMAND),
        );
        assert_eq!(
            app.ed.doc.electronics.components.len(),
            1,
            "global undo restores the deleted component"
        );
        assert_eq!(
            app.ed.doc.electronics.components[&id].schematic.position,
            moved
        );
    }

    #[test]
    fn fit_includes_return_wires_and_tracks_beyond_component_bounds() {
        let mut model = Electronics::demo();
        // A detour outside all symbol bounds also exercises zooming out on narrow screens.
        model
            .wires
            .values_mut()
            .next()
            .unwrap()
            .points
            .insert(1, DVec2::new(-500.0, -300.0));
        model.tracks.insert(
            "detour".into(),
            Track {
                id: "detour".into(),
                net: "vcc".into(),
                layer: CopperLayer::Front,
                width: 1.0,
                points: vec![DVec2::new(-300.0, -200.0), DVec2::new(450.0, 150.0)],
            },
        );
        for size in [Vec2::new(900.0, 600.0), Vec2::new(320.0, 260.0)] {
            let rect = Rect::from_min_size(Pos2::new(20.0, 80.0), size);
            for pcb in [false, true] {
                let mut editor = ElectronicsEditor::default();
                editor.fit_view(rect, &model, pcb);
                let visible = rect.shrink(20.0);
                let routes: Vec<_> = if pcb {
                    model.tracks.values().map(|t| &t.points).collect()
                } else {
                    model.wires.values().map(|w| &w.points).collect()
                };
                for point in routes.into_iter().flatten() {
                    assert!(
                        visible.contains(editor.screen(rect, *point, pcb)),
                        "route point {point:?} clipped in {size:?}, pcb={pcb}"
                    );
                }
                for component in model.components.values() {
                    assert!(visible.contains(editor.screen(
                        rect,
                        placement(component, pcb).position,
                        pcb
                    )));
                }
                if pcb {
                    for corner in [
                        DVec2::ZERO,
                        DVec2::new(model.board.width, model.board.height),
                    ] {
                        assert!(visible.contains(editor.screen(rect, corner, true)));
                    }
                }
            }
        }
    }

    #[test]
    fn disconnect_reassigns_pin_and_undo_restores_incident_paths() {
        let mut ed = editor();
        let start = ed
            .doc
            .electronics
            .pin_position(&pin("j1", "1"), true)
            .unwrap();
        let end = ed
            .doc
            .electronics
            .pin_position(&pin("r1", "1"), true)
            .unwrap();
        ed.doc.transact("track fixture", |tx| {
            let model = tx.electronics_mut();
            model.tracks.insert(
                "incident".into(),
                Track {
                    id: "incident".into(),
                    net: "vcc".into(),
                    layer: CopperLayer::Front,
                    width: 0.5,
                    points: vec![start, end],
                },
            );
            model.tracks.insert(
                "unrelated".into(),
                Track {
                    id: "unrelated".into(),
                    net: "vcc".into(),
                    layer: CopperLayer::Front,
                    width: 0.5,
                    points: vec![DVec2::new(2.0, 2.0), DVec2::new(4.0, 2.0)],
                },
            );
            model.wires.insert(
                "unrelated".into(),
                Wire {
                    id: "unrelated".into(),
                    net: "vcc".into(),
                    points: vec![DVec2::new(2.0, 2.0), DVec2::new(4.0, 2.0)],
                },
            );
        });
        let before = ed.doc.electronics.clone();
        let mut ui = ElectronicsEditor::default();
        ui.disconnect_pin(&mut ed, &pin("r1", "1"));
        assert!(net_for_pin(&ed.doc.electronics, &pin("r1", "1")).is_none());
        assert!(!ed.doc.electronics.wires.contains_key("wire_vcc"));
        assert!(!ed.doc.electronics.tracks.contains_key("incident"));
        assert_eq!(
            ed.doc.electronics.tracks["unrelated"],
            before.tracks["unrelated"]
        );
        assert_eq!(
            ed.doc.electronics.wires["unrelated"],
            before.wires["unrelated"]
        );
        assert_eq!(
            ed.doc.electronics.wires["wire_gnd"],
            before.wires["wire_gnd"]
        );
        let disconnected = ed.doc.electronics.clone();
        ui.active_net = Some("gnd".into());
        ui.route_pin(&mut ed, pin("r1", "1"), false);
        ui.route_pin(&mut ed, pin("j1", "2"), false);
        assert!(ui.status.is_empty(), "{}", ui.status);
        assert_eq!(
            net_for_pin(&ed.doc.electronics, &pin("r1", "1"))
                .unwrap()
                .id,
            "gnd"
        );
        ed.doc.undo();
        assert_eq!(ed.doc.electronics, disconnected);
        ed.doc.undo();
        assert_eq!(
            ed.doc.electronics, before,
            "disconnect is one atomic undo entry"
        );
    }

    #[test]
    fn route_reuses_schematic_net_and_is_one_undo_step() {
        let mut ed = editor();
        let before = ed.doc.electronics.clone();
        let mut ui = ElectronicsEditor::default();
        ui.route_pin(&mut ed, pin("j1", "1"), true);
        assert_eq!(
            ed.doc.electronics, before,
            "starting a route is only a preview"
        );
        ui.route_pin(&mut ed, pin("r1", "1"), true);
        assert!(ui.status.is_empty());
        assert_eq!(ed.doc.electronics.tracks.len(), 1);
        assert_eq!(
            ed.doc.electronics.tracks.values().next().unwrap().net,
            "vcc"
        );
        assert_eq!(ed.doc.electronics.nets, before.nets);
        assert!(
            !ed.doc
                .electronics
                .check_rules()
                .iter()
                .any(|i| i.code == "unrouted_net" && i.objects.contains(&"vcc".into()))
        );
        ed.doc.undo();
        assert_eq!(ed.doc.electronics, before);
    }

    #[test]
    fn route_cannot_join_different_nets() {
        let mut ed = editor();
        let before = ed.doc.electronics.clone();
        let mut ui = ElectronicsEditor::default();
        ui.route_pin(&mut ed, pin("j1", "1"), true);
        ui.route_pin(&mut ed, pin("d1", "2"), true);
        assert_eq!(ed.doc.electronics, before);
        assert!(ui.routing.is_some());
        assert!(ui.status.contains("short"));
    }

    #[test]
    fn move_keeps_schematic_endpoints_attached_and_undo_restores_both() {
        let mut ed = editor();
        let before = ed.doc.electronics.clone();
        let old_pin = before.pin_position(&pin("r1", "1"), false).unwrap();
        let mut component = before.components["r1"].clone();
        component.schematic.position += DVec2::new(10.0, 5.0);
        let mut ui = ElectronicsEditor::default();
        ui.update_component(&mut ed, component, false, "move");
        assert!(ui.status.is_empty(), "{}", ui.status);
        let new_pin = ed
            .doc
            .electronics
            .pin_position(&pin("r1", "1"), false)
            .unwrap();
        assert_ne!(old_pin, new_pin);
        let wire = ed
            .doc
            .electronics
            .wires
            .values()
            .find(|w| w.net == "vcc")
            .unwrap();
        assert_eq!(wire.points.last(), Some(&new_pin));
        assert!(
            !ed.doc
                .electronics
                .check_rules()
                .iter()
                .any(|i| i.code == "dangling_wire")
        );
        ed.doc.undo();
        assert_eq!(ed.doc.electronics, before);
    }

    #[test]
    fn move_updates_both_ends_of_a_self_connected_wire() {
        let mut ed = crate::testing::Harness::new().ed;
        let mut model = Electronics::demo();
        model.components.retain(|id, _| id == "r1");
        model.nets.clear();
        model.wires.clear();
        model.nets.insert(
            "loop".into(),
            Net {
                id: "loop".into(),
                name: "loop".into(),
                pins: vec![pin("r1", "1"), pin("r1", "2")],
            },
        );
        let a = model.pin_position(&pin("r1", "1"), false).unwrap();
        let b = model.pin_position(&pin("r1", "2"), false).unwrap();
        model.wires.insert(
            "w".into(),
            Wire {
                id: "w".into(),
                net: "loop".into(),
                points: vec![a, b],
            },
        );
        ed.doc
            .transact("fixture", |tx| *tx.electronics_mut() = model);
        let mut component = ed.doc.electronics.components["r1"].clone();
        let delta = DVec2::new(10.0, 5.0);
        component.schematic.position += delta;
        ElectronicsEditor::default().update_component(&mut ed, component, false, "move");
        assert_eq!(
            ed.doc.electronics.wires["w"].points,
            vec![a + delta, b + delta]
        );
        let mut rotated = ed.doc.electronics.components["r1"].clone();
        rotated.schematic.rotation = std::f64::consts::PI;
        ElectronicsEditor::default().update_component(&mut ed, rotated, false, "rotate");
        let ends = &ed.doc.electronics.wires["w"].points;
        assert!(ends[0].distance(b + delta) < 1e-8);
        assert!(ends[1].distance(a + delta) < 1e-8);
    }

    #[test]
    fn locked_component_move_is_atomic() {
        let mut ed = editor();
        ed.doc.transact("lock", |tx| {
            tx.electronics_mut()
                .components
                .get_mut("r1")
                .unwrap()
                .locked = true
        });
        let before = ed.doc.electronics.clone();
        let mut component = before.components["r1"].clone();
        component.schematic.position += DVec2::new(10.0, 5.0);
        let mut ui = ElectronicsEditor::default();
        ui.update_component(&mut ed, component, false, "move");
        assert_eq!(ed.doc.electronics, before);
        assert!(!ui.status.is_empty());
        ui.disconnect_pin(&mut ed, &pin("r1", "1"));
        assert_eq!(ed.doc.electronics, before);
        assert!(ui.status.contains("Unlock"));
    }

    #[test]
    fn ai_change_cancels_stale_route_without_overwriting_new_net() {
        let mut ed = editor();
        let mut ui = ElectronicsEditor::default();
        ui.route_pin(&mut ed, pin("j1", "1"), true);
        ed.doc.transact("AI net rename", |tx| {
            tx.electronics_mut().nets.get_mut("vcc").unwrap().name = "USB_5V".into()
        });
        let changed = ed.doc.electronics.clone();
        ui.route_pin(&mut ed, pin("r1", "1"), true);
        assert_eq!(ed.doc.electronics, changed);
        assert!(ui.routing.is_none());
        assert!(ui.status.contains("updated"));
    }
}
