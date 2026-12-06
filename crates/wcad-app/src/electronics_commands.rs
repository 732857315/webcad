//! Discoverable workspace and collaboration commands, shared by GUI and command-line users.
use crate::commands::{CommandKind, CommandRegistry, CommandSpec, RibbonTab};
use crate::editor::{AppRequest, Workspace};
use crate::i18n::Lang;

pub fn register(registry: &mut CommandRegistry) {
    for spec in [
        CommandSpec {
            name: "SCHEMATIC",
            aliases: &[],
            label: |l| {
                if l == Lang::Zh {
                    "电路图"
                } else {
                    "Schematic"
                }
            },
            icon: "S",
            tab: Some(RibbonTab::View),
            group: "electronics",
            kind: CommandKind::Action(|ed| {
                ed.requests
                    .push(AppRequest::SetWorkspace(Workspace::Schematic))
            }),
        },
        CommandSpec {
            name: "PCB",
            aliases: &[],
            label: |_| "PCB",
            icon: "P",
            tab: Some(RibbonTab::View),
            group: "electronics",
            kind: CommandKind::Action(|ed| {
                ed.requests.push(AppRequest::SetWorkspace(Workspace::Pcb))
            }),
        },
        CommandSpec {
            name: "AIWORKSPACE",
            aliases: &["AI"],
            label: |l| {
                if l == Lang::Zh {
                    "AI 协同编辑"
                } else {
                    "AI collaboration"
                }
            },
            icon: "AI",
            tab: Some(RibbonTab::View),
            group: "electronics",
            kind: CommandKind::Action(|ed| ed.requests.push(AppRequest::ShowAutomation)),
        },
        CommandSpec {
            name: "EDACHECK",
            aliases: &[],
            label: |l| {
                if l == Lang::Zh {
                    "电路检查"
                } else {
                    "Circuit checks"
                }
            },
            icon: "?",
            tab: Some(RibbonTab::View),
            group: "electronics",
            kind: CommandKind::Action(|ed| {
                let issues = ed.doc.electronics.check_rules();
                ed.info(format!("{} electronics issues", issues.len()));
                for issue in issues {
                    ed.info(format!("{}: {}", issue.code, issue.message));
                }
            }),
        },
    ] {
        registry.add(spec);
    }
}
