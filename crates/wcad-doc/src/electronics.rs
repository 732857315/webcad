//! Shared schematic and PCB model. All distances are millimetres and rotations are radians.
//!
//! Stable string identifiers let a person and an automated editor refer to the same objects.
//! Apply a batch with [`Electronics::apply_operations`] before committing it in a document
//! transaction: failed batches never partially change the original circuit.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use wcad_math::DVec2;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Electronics {
    pub components: BTreeMap<String, Component>,
    pub nets: BTreeMap<String, Net>,
    pub wires: BTreeMap<String, Wire>,
    pub tracks: BTreeMap<String, Track>,
    pub board: Board,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Component {
    pub id: String,
    pub reference: String,
    pub value: String,
    pub kind: ComponentKind,
    pub schematic: Placement,
    pub pcb: Placement,
    #[serde(default)]
    pub locked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentKind {
    Resistor,
    Capacitor,
    Led,
    Connector2,
}

#[derive(Clone, Copy, Debug)]
pub struct PinDescriptor {
    pub number: &'static str,
    pub name: &'static str,
    pub schematic: DVec2,
    pub pcb: DVec2,
}

const PASSIVE_PINS: [PinDescriptor; 2] = [
    PinDescriptor {
        number: "1",
        name: "1",
        schematic: DVec2::new(-5.0, 0.0),
        pcb: DVec2::new(-2.5, 0.0),
    },
    PinDescriptor {
        number: "2",
        name: "2",
        schematic: DVec2::new(5.0, 0.0),
        pcb: DVec2::new(2.5, 0.0),
    },
];
const LED_PINS: [PinDescriptor; 2] = [
    PinDescriptor {
        number: "1",
        name: "A",
        schematic: DVec2::new(-5.0, 0.0),
        pcb: DVec2::new(-2.5, 0.0),
    },
    PinDescriptor {
        number: "2",
        name: "K",
        schematic: DVec2::new(5.0, 0.0),
        pcb: DVec2::new(2.5, 0.0),
    },
];
const CONNECTOR_PINS: [PinDescriptor; 2] = [
    PinDescriptor {
        number: "1",
        name: "1",
        schematic: DVec2::new(-5.0, 0.0),
        pcb: DVec2::new(-1.27, 0.0),
    },
    PinDescriptor {
        number: "2",
        name: "2",
        schematic: DVec2::new(5.0, 0.0),
        pcb: DVec2::new(1.27, 0.0),
    },
];

impl ComponentKind {
    pub fn pins(self) -> &'static [PinDescriptor] {
        match self {
            Self::Led => &LED_PINS,
            Self::Connector2 => &CONNECTOR_PINS,
            _ => &PASSIVE_PINS,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Resistor => "Resistor",
            Self::Capacitor => "Capacitor",
            Self::Led => "LED",
            Self::Connector2 => "2-pin connector",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub position: DVec2,
    pub rotation: f64,
}

impl Placement {
    pub fn transform(self, point: DVec2) -> DVec2 {
        let (s, c) = self.rotation.sin_cos();
        self.position + DVec2::new(c * point.x - s * point.y, s * point.x + c * point.y)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Net {
    pub id: String,
    pub name: String,
    pub pins: Vec<PinRef>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinRef {
    pub component: String,
    pub pin: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wire {
    pub id: String,
    pub net: String,
    pub points: Vec<DVec2>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Track {
    pub id: String,
    pub net: String,
    pub layer: CopperLayer,
    pub width: f64,
    pub points: Vec<DVec2>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopperLayer {
    Front,
    Back,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Board {
    pub width: f64,
    pub height: f64,
    pub clearance: f64,
}

impl Default for Board {
    fn default() -> Self {
        Self {
            width: 100.0,
            height: 80.0,
            clearance: 0.25,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleIssue {
    pub severity: String,
    pub code: String,
    pub message: String,
    pub objects: Vec<String>,
}

/// AI-friendly, atomic patch vocabulary. Referenced objects may be introduced later in a batch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum EdaOperation {
    PutComponent { component: Component },
    RemoveComponent { id: String },
    PutNet { net: Net },
    RemoveNet { id: String },
    PutWire { wire: Wire },
    RemoveWire { id: String },
    PutTrack { track: Track },
    RemoveTrack { id: String },
    SetBoard { board: Board },
}

impl Electronics {
    pub fn pin_position(&self, pin: &PinRef, pcb: bool) -> Option<DVec2> {
        let component = self.components.get(&pin.component)?;
        let descriptor = component.kind.pins().iter().find(|p| p.number == pin.pin)?;
        Some(if pcb {
            component.pcb.transform(descriptor.pcb)
        } else {
            component.schematic.transform(descriptor.schematic)
        })
    }

    /// Validate structure and finite geometry; editable electrical/clearance problems are DRC issues.
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("board width", self.board.width),
            ("board height", self.board.height),
        ] {
            if !value.is_finite() || value <= 0.0 {
                return Err(format!("{name} must be finite and positive"));
            }
        }
        if !self.board.clearance.is_finite() || self.board.clearance < 0.0 {
            return Err("board clearance must be finite and non-negative".into());
        }
        let mut references = BTreeSet::new();
        for (id, component) in &self.components {
            validate_id(id, &component.id)?;
            if component.reference.trim().is_empty()
                || !references.insert(component.reference.to_lowercase())
            {
                return Err(format!(
                    "component {id} needs a unique, non-empty reference"
                ));
            }
            for placement in [component.schematic, component.pcb] {
                if !placement.position.is_finite() || !placement.rotation.is_finite() {
                    return Err(format!("component {id} has non-finite placement"));
                }
            }
        }
        let mut memberships = BTreeSet::new();
        let mut names = BTreeSet::new();
        for (id, net) in &self.nets {
            validate_id(id, &net.id)?;
            if net.name.trim().is_empty() || !names.insert(net.name.to_lowercase()) {
                return Err(format!("net {id} needs a unique, non-empty name"));
            }
            for pin in &net.pins {
                if self.pin_position(pin, false).is_none() {
                    return Err(format!(
                        "net {id} refers to missing pin {}.{}",
                        pin.component, pin.pin
                    ));
                }
                if !memberships.insert(pin) {
                    return Err(format!(
                        "pin {}.{} belongs to more than one net entry",
                        pin.component, pin.pin
                    ));
                }
            }
        }
        for (id, wire) in &self.wires {
            validate_id(id, &wire.id)?;
            validate_path(id, &wire.points)?;
            if !self.nets.contains_key(&wire.net) {
                return Err(format!("wire {id} refers to missing net {}", wire.net));
            }
        }
        for (id, track) in &self.tracks {
            validate_id(id, &track.id)?;
            validate_path(id, &track.points)?;
            if !self.nets.contains_key(&track.net) {
                return Err(format!("track {id} refers to missing net {}", track.net));
            }
            if !track.width.is_finite() || track.width <= 0.0 {
                return Err(format!("track {id} width must be finite and positive"));
            }
        }
        Ok(())
    }

    pub fn apply_operations(&self, operations: &[EdaOperation]) -> Result<Self, String> {
        let mut next = self.clone();
        for operation in operations {
            match operation {
                EdaOperation::PutComponent { component } => {
                    if let Some(old) = next.components.get(&component.id) {
                        let mut unlocked = old.clone();
                        unlocked.locked = component.locked;
                        if old.locked && &unlocked != component {
                            return Err(format!(
                                "component {} is locked; unlock it before editing",
                                old.id
                            ));
                        }
                    }
                    next.components
                        .insert(component.id.clone(), component.clone());
                }
                EdaOperation::RemoveComponent { id } => {
                    let component = next
                        .components
                        .get(id)
                        .ok_or_else(|| format!("unknown component {id}"))?;
                    if component.locked {
                        return Err(format!(
                            "component {id} is locked; unlock it before removing"
                        ));
                    }
                    next.components.remove(id);
                    for net in next.nets.values_mut() {
                        net.pins.retain(|pin| &pin.component != id);
                    }
                }
                EdaOperation::PutNet { net } => {
                    next.nets.insert(net.id.clone(), net.clone());
                }
                EdaOperation::RemoveNet { id } => {
                    next.nets
                        .remove(id)
                        .ok_or_else(|| format!("unknown net {id}"))?;
                    next.wires.retain(|_, wire| &wire.net != id);
                    next.tracks.retain(|_, track| &track.net != id);
                }
                EdaOperation::PutWire { wire } => {
                    next.wires.insert(wire.id.clone(), wire.clone());
                }
                EdaOperation::RemoveWire { id } => {
                    next.wires
                        .remove(id)
                        .ok_or_else(|| format!("unknown wire {id}"))?;
                }
                EdaOperation::PutTrack { track } => {
                    next.tracks.insert(track.id.clone(), track.clone());
                }
                EdaOperation::RemoveTrack { id } => {
                    next.tracks
                        .remove(id)
                        .ok_or_else(|| format!("unknown track {id}"))?;
                }
                EdaOperation::SetBoard { board } => {
                    next.board = board.clone();
                }
            }
        }
        next.validate()?;
        Ok(next)
    }

    /// Basic electrical and physical checks for the built-in two-pin through-hole footprints.
    /// Pads have a 0.75 mm radius. This is an editing aid, not a manufacturing sign-off.
    pub fn check_rules(&self) -> Vec<RuleIssue> {
        let mut issues = Vec::new();
        if let Err(message) = self.validate() {
            issues.push(issue("error", "invalid_model", message, vec![]));
            return issues;
        }
        let membership: BTreeMap<_, _> = self
            .nets
            .values()
            .flat_map(|net| {
                net.pins
                    .iter()
                    .map(move |pin| (pin.clone(), net.id.as_str()))
            })
            .collect();
        let mut pads = Vec::new();
        for component in self.components.values() {
            for pin in component.kind.pins() {
                let pin_ref = PinRef {
                    component: component.id.clone(),
                    pin: pin.number.into(),
                };
                let point = self.pin_position(&pin_ref, true).unwrap();
                let net = membership.get(&pin_ref).copied();
                if net.is_none() {
                    issues.push(issue(
                        "warning",
                        "unconnected_pin",
                        format!(
                            "{}.{} is not assigned to a net",
                            component.reference, pin.number
                        ),
                        vec![component.id.clone()],
                    ));
                }
                if !self.inside_board(point, 0.75 + self.board.clearance) {
                    issues.push(issue(
                        "error",
                        "pad_board_edge",
                        format!(
                            "{}.{} violates board edge clearance",
                            component.reference, pin.number
                        ),
                        vec![component.id.clone()],
                    ));
                }
                pads.push((pin_ref, point, net));
            }
        }
        for net in self.nets.values() {
            if net.pins.len() < 2 {
                issues.push(issue(
                    "warning",
                    "single_pin_net",
                    format!("Net {} has fewer than two pins", net.name),
                    vec![net.id.clone()],
                ));
            } else if !self.net_is_routed(net) {
                issues.push(issue(
                    "warning",
                    "unrouted_net",
                    format!("Net {} is not fully routed on the PCB", net.name),
                    vec![net.id.clone()],
                ));
            }
        }
        // Wires are explicit schematic geometry. Moving a component never silently changes
        // its electrical membership; report stale endpoints so an editor can reconnect them.
        for wire in self.wires.values() {
            let net = &self.nets[&wire.net];
            for point in [wire.points[0], *wire.points.last().unwrap()] {
                let touches_pin = net.pins.iter().any(|pin| {
                    self.pin_position(pin, false)
                        .is_some_and(|p| p.distance(point) < 1e-6)
                });
                let touches_wire = self.wires.values().any(|other| {
                    other.id != wire.id
                        && other.net == wire.net
                        && point_path_distance(point, &other.points) < 1e-6
                });
                if !touches_pin && !touches_wire {
                    issues.push(issue(
                        "warning",
                        "dangling_wire",
                        format!(
                            "Wire {} has an endpoint disconnected from its net pins",
                            wire.id
                        ),
                        vec![wire.id.clone(), wire.net.clone()],
                    ));
                }
            }
        }
        let tracks: Vec<_> = self.tracks.values().collect();
        for (i, track) in tracks.iter().enumerate() {
            if track
                .points
                .iter()
                .any(|p| !self.inside_board(*p, track.width / 2.0 + self.board.clearance))
            {
                issues.push(issue(
                    "error",
                    "track_board_edge",
                    format!("Track {} violates board edge clearance", track.id),
                    vec![track.id.clone()],
                ));
            }
            for other in &tracks[i + 1..] {
                if track.net != other.net
                    && track.layer == other.layer
                    && paths_distance(&track.points, &other.points)
                        < (track.width + other.width) / 2.0 + self.board.clearance - 1e-9
                {
                    issues.push(issue(
                        "error",
                        "track_clearance",
                        format!(
                            "Tracks {} and {} have insufficient clearance",
                            track.id, other.id
                        ),
                        vec![track.id.clone(), other.id.clone()],
                    ));
                }
            }
            for (pin, point, net) in &pads {
                if *net != Some(track.net.as_str())
                    && point_path_distance(*point, &track.points)
                        < track.width / 2.0 + 0.75 + self.board.clearance - 1e-9
                {
                    issues.push(issue(
                        "error",
                        "track_pad_clearance",
                        format!(
                            "Track {} is too close to pin {}.{} on another net",
                            track.id, pin.component, pin.pin
                        ),
                        vec![track.id.clone(), pin.component.clone()],
                    ));
                }
            }
        }
        for (i, (a, p, net)) in pads.iter().enumerate() {
            for (b, q, other_net) in &pads[i + 1..] {
                if (net.is_none() || net != other_net)
                    && p.distance(*q) < 1.5 + self.board.clearance - 1e-9
                {
                    issues.push(issue(
                        "error",
                        "pad_clearance",
                        format!(
                            "Pins {}.{} and {}.{} have insufficient clearance",
                            a.component, a.pin, b.component, b.pin
                        ),
                        vec![a.component.clone(), b.component.clone()],
                    ));
                }
            }
        }
        issues
    }

    fn inside_board(&self, point: DVec2, margin: f64) -> bool {
        point.x >= margin
            && point.y >= margin
            && point.x <= self.board.width - margin
            && point.y <= self.board.height - margin
    }

    // Build a conductive graph of pads and polylines; opposite copper layers connect only
    // through a through-hole pad. Crossing same-layer tracks are electrically connected.
    fn net_is_routed(&self, net: &Net) -> bool {
        let pins: Vec<_> = net
            .pins
            .iter()
            .filter_map(|p| self.pin_position(p, true))
            .collect();
        let tracks: Vec<_> = self.tracks.values().filter(|t| t.net == net.id).collect();
        let mut parent: Vec<_> = (0..pins.len() + tracks.len()).collect();
        for (i, p) in pins.iter().enumerate() {
            for (j, q) in pins.iter().enumerate().skip(i + 1) {
                if p.distance(*q) <= 1.5 + 1e-9 {
                    join(&mut parent, i, j);
                }
            }
            for (j, track) in tracks.iter().enumerate() {
                if point_path_distance(*p, &track.points) <= 0.75 + track.width / 2.0 + 1e-9 {
                    join(&mut parent, i, pins.len() + j);
                }
            }
        }
        for (i, track) in tracks.iter().enumerate() {
            for (j, other) in tracks.iter().enumerate().skip(i + 1) {
                if track.layer == other.layer
                    && paths_distance(&track.points, &other.points)
                        <= (track.width + other.width) / 2.0 + 1e-9
                {
                    join(&mut parent, pins.len() + i, pins.len() + j);
                }
            }
        }
        (1..pins.len()).all(|i| root(&parent, i) == root(&parent, 0))
    }

    /// A small resistor/LED circuit, with editable schematic wires and an unrouted PCB.
    pub fn demo() -> Self {
        let mut circuit = Self::default();
        for (id, reference, value, kind, schematic, pcb) in [
            (
                "j1",
                "J1",
                "5V",
                ComponentKind::Connector2,
                DVec2::new(15.0, 35.0),
                DVec2::new(15.0, 30.0),
            ),
            (
                "r1",
                "R1",
                "330 Ω",
                ComponentKind::Resistor,
                DVec2::new(40.0, 50.0),
                DVec2::new(40.0, 45.0),
            ),
            (
                "d1",
                "D1",
                "LED",
                ComponentKind::Led,
                DVec2::new(65.0, 35.0),
                DVec2::new(65.0, 30.0),
            ),
        ] {
            circuit.components.insert(
                id.into(),
                Component {
                    id: id.into(),
                    reference: reference.into(),
                    value: value.into(),
                    kind,
                    schematic: Placement {
                        position: schematic,
                        rotation: 0.0,
                    },
                    pcb: Placement {
                        position: pcb,
                        rotation: 0.0,
                    },
                    locked: false,
                },
            );
        }
        for (id, name, ends, points) in [
            (
                "vcc",
                "+5V",
                [("j1", "1"), ("r1", "1")],
                vec![
                    DVec2::new(10.0, 35.0),
                    DVec2::new(10.0, 50.0),
                    DVec2::new(35.0, 50.0),
                ],
            ),
            (
                "led",
                "LED_A",
                [("r1", "2"), ("d1", "1")],
                vec![
                    DVec2::new(45.0, 50.0),
                    DVec2::new(60.0, 50.0),
                    DVec2::new(60.0, 35.0),
                ],
            ),
            (
                "gnd",
                "GND",
                [("d1", "2"), ("j1", "2")],
                vec![
                    DVec2::new(70.0, 35.0),
                    DVec2::new(70.0, 20.0),
                    DVec2::new(20.0, 20.0),
                    DVec2::new(20.0, 35.0),
                ],
            ),
        ] {
            circuit.nets.insert(
                id.into(),
                Net {
                    id: id.into(),
                    name: name.into(),
                    pins: ends
                        .into_iter()
                        .map(|(component, pin)| PinRef {
                            component: component.into(),
                            pin: pin.into(),
                        })
                        .collect(),
                },
            );
            let wire_id = format!("wire_{id}");
            circuit.wires.insert(
                wire_id.clone(),
                Wire {
                    id: wire_id,
                    net: id.into(),
                    points,
                },
            );
        }
        circuit
    }
}

fn validate_id(key: &str, id: &str) -> Result<(), String> {
    if id.trim().is_empty() || id != key || id != id.trim() {
        Err(format!(
            "object ID {id:?} must be non-empty, trimmed and match its map key {key:?}"
        ))
    } else {
        Ok(())
    }
}

fn validate_path(id: &str, points: &[DVec2]) -> Result<(), String> {
    if points.len() < 2
        || points.iter().any(|p| !p.is_finite())
        || points
            .windows(2)
            .any(|p| p[0].distance_squared(p[1]) < 1e-18)
    {
        Err(format!(
            "path {id} needs at least two finite points and non-zero segments"
        ))
    } else {
        Ok(())
    }
}

fn issue(severity: &str, code: &str, message: String, objects: Vec<String>) -> RuleIssue {
    RuleIssue {
        severity: severity.into(),
        code: code.into(),
        message,
        objects,
    }
}

fn root(parent: &[usize], mut i: usize) -> usize {
    while parent[i] != i {
        i = parent[i];
    }
    i
}

fn join(parent: &mut [usize], a: usize, b: usize) {
    let a = root(parent, a);
    let b = root(parent, b);
    parent[b] = a;
}

fn point_segment_distance(p: DVec2, a: DVec2, b: DVec2) -> f64 {
    let d = b - a;
    let t = ((p - a).dot(d) / d.length_squared()).clamp(0.0, 1.0);
    p.distance(a + t * d)
}

fn point_path_distance(p: DVec2, points: &[DVec2]) -> f64 {
    points
        .windows(2)
        .map(|s| point_segment_distance(p, s[0], s[1]))
        .fold(f64::INFINITY, f64::min)
}

fn segment_distance(a: DVec2, b: DVec2, c: DVec2, d: DVec2) -> f64 {
    let ab = b - a;
    let cd = d - c;
    let cross = ab.perp_dot(cd);
    if cross.abs() > 1e-12 {
        let ac = c - a;
        let t = ac.perp_dot(cd) / cross;
        let u = ac.perp_dot(ab) / cross;
        if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
            return 0.0;
        }
    }
    point_segment_distance(a, c, d)
        .min(point_segment_distance(b, c, d))
        .min(point_segment_distance(c, a, b))
        .min(point_segment_distance(d, a, b))
}

fn paths_distance(a: &[DVec2], b: &[DVec2]) -> f64 {
    a.windows(2)
        .flat_map(|a| {
            b.windows(2)
                .map(move |b| segment_distance(a[0], a[1], b[0], b[1]))
        })
        .fold(f64::INFINITY, f64::min)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_is_valid_and_pin_rotation_is_consistent() {
        let mut circuit = Electronics::demo();
        circuit.validate().unwrap();
        assert_eq!(
            circuit
                .check_rules()
                .iter()
                .filter(|i| i.code == "unrouted_net")
                .count(),
            3
        );
        let pin = PinRef {
            component: "r1".into(),
            pin: "2".into(),
        };
        circuit.components.get_mut("r1").unwrap().pcb = Placement {
            position: DVec2::new(10.0, 10.0),
            rotation: std::f64::consts::FRAC_PI_2,
        };
        assert!(
            circuit
                .pin_position(&pin, true)
                .unwrap()
                .distance(DVec2::new(10.0, 12.5))
                < 1e-10
        );
    }

    #[test]
    fn invalid_batches_are_atomic_and_locked_components_are_protected() {
        let mut circuit = Electronics::demo();
        circuit.components.get_mut("r1").unwrap().locked = true;
        let before = circuit.clone();
        let mut edited = circuit.components["r1"].clone();
        edited.pcb.position.x += 2.0;
        assert!(
            circuit
                .apply_operations(&[EdaOperation::PutComponent { component: edited }])
                .is_err()
        );
        assert!(
            circuit
                .apply_operations(&[EdaOperation::RemoveComponent { id: "r1".into() }])
                .is_err()
        );
        assert!(
            circuit
                .apply_operations(&[
                    EdaOperation::RemoveNet { id: "gnd".into() },
                    EdaOperation::SetBoard {
                        board: Board {
                            width: -1.0,
                            ..Board::default()
                        }
                    }
                ])
                .is_err()
        );
        assert_eq!(circuit, before);
        let mut unlocked = circuit.components["r1"].clone();
        unlocked.locked = false;
        assert!(
            circuit
                .apply_operations(&[
                    EdaOperation::PutComponent {
                        component: unlocked
                    },
                    EdaOperation::RemoveComponent { id: "r1".into() }
                ])
                .is_ok()
        );
    }

    #[test]
    fn invalid_net_membership_and_non_finite_geometry_are_rejected() {
        let mut circuit = Electronics::demo();
        circuit.nets.get_mut("gnd").unwrap().pins.push(PinRef {
            component: "r1".into(),
            pin: "1".into(),
        });
        assert!(circuit.validate().is_err());
        let mut circuit = Electronics::demo();
        circuit.components.get_mut("r1").unwrap().pcb.position.x = f64::NAN;
        assert!(circuit.validate().is_err());
        assert_eq!(circuit.check_rules()[0].code, "invalid_model");
    }

    #[test]
    fn moving_a_schematic_component_reports_stale_wire_endpoints() {
        let mut circuit = Electronics::demo();
        assert!(
            !circuit
                .check_rules()
                .iter()
                .any(|i| i.code == "dangling_wire")
        );
        circuit
            .components
            .get_mut("r1")
            .unwrap()
            .schematic
            .position
            .y += 5.0;
        assert_eq!(
            circuit
                .check_rules()
                .iter()
                .filter(|i| i.code == "dangling_wire")
                .count(),
            2
        );
        assert_eq!(circuit.nets["vcc"].pins.len(), 2);
    }

    #[test]
    fn routed_graph_and_copper_layers_are_checked() {
        let mut circuit = Electronics::demo();
        let pins = &circuit.nets["vcc"].pins;
        let a = circuit.pin_position(&pins[0], true).unwrap();
        let b = circuit.pin_position(&pins[1], true).unwrap();
        let middle = (a + b) / 2.0;
        circuit.tracks.insert(
            "t1".into(),
            Track {
                id: "t1".into(),
                net: "vcc".into(),
                layer: CopperLayer::Front,
                width: 0.5,
                points: vec![a, middle],
            },
        );
        circuit.tracks.insert(
            "t2".into(),
            Track {
                id: "t2".into(),
                net: "vcc".into(),
                layer: CopperLayer::Back,
                width: 0.5,
                points: vec![middle, b],
            },
        );
        assert!(!circuit.net_is_routed(&circuit.nets["vcc"]));
        circuit.tracks.get_mut("t2").unwrap().layer = CopperLayer::Front;
        assert!(circuit.net_is_routed(&circuit.nets["vcc"]));
        circuit.tracks.insert(
            "short".into(),
            Track {
                id: "short".into(),
                net: "gnd".into(),
                layer: CopperLayer::Front,
                width: 0.5,
                points: vec![middle - DVec2::Y * 5.0, middle + DVec2::Y * 5.0],
            },
        );
        assert!(
            circuit
                .check_rules()
                .iter()
                .any(|i| i.code == "track_clearance")
        );
        circuit.tracks.get_mut("short").unwrap().layer = CopperLayer::Back;
        assert!(
            !circuit
                .check_rules()
                .iter()
                .any(|i| i.code == "track_clearance")
        );
    }

    #[test]
    fn remove_net_cascades_paths_and_operation_json_is_stable() {
        let circuit = Electronics::demo();
        let op: EdaOperation = serde_json::from_str(r#"{"op":"remove_net","id":"vcc"}"#).unwrap();
        let edited = circuit.apply_operations(&[op]).unwrap();
        assert!(!edited.nets.contains_key("vcc"));
        assert!(!edited.wires.values().any(|w| w.net == "vcc"));
        assert!(circuit.nets.contains_key("vcc"));
        assert_eq!(
            serde_json::to_value(ComponentKind::Connector2).unwrap(),
            "connector2"
        );
        assert!(
            serde_json::from_str::<EdaOperation>(r#"{"op":"remove_net","id":"vcc","force":true}"#)
                .is_err()
        );
        assert!(serde_json::from_str::<PinRef>(r#"{"component":"r1","pin":1}"#).is_err());
    }
}
