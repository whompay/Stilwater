// SPDX-License-Identifier: Apache-2.0
//! Action-key catalog and trigger timing facts used by the state machine.

use super::{Action, Height, Seat, VERIFIED_ACTION_KEYS, VehicleClass};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TriggerFrame {
    pub key: &'static str,
    pub frame: u16,
}
pub const DRIVER_HIGH_TRIGGERS: [TriggerFrame; 3] = [
    TriggerFrame {
        key: "vehicle scale start",
        frame: 18,
    },
    TriggerFrame {
        key: "human entered vehicle",
        frame: 30,
    },
    TriggerFrame {
        key: "vehicle scale end",
        frame: 38,
    },
];
pub const DRIVER_MED_TRIGGERS: [TriggerFrame; 3] = [
    TriggerFrame {
        key: "vehicle scale start",
        frame: 23,
    },
    TriggerFrame {
        key: "human entered vehicle",
        frame: 23,
    },
    TriggerFrame {
        key: "vehicle scale end",
        frame: 42,
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionKey {
    pub key: &'static str,
    pub seat: Option<Seat>,
    pub action: Action,
    pub height: Option<Height>,
}
pub fn catalog() -> Vec<ActionKey> {
    let mut out = Vec::with_capacity(VERIFIED_ACTION_KEYS.len());
    for &key in VERIFIED_ACTION_KEYS {
        let action = if key.starts_with("vehicle enter") {
            Action::Enter
        } else if key.contains("dive") || key.contains("overturned") || key.contains("jump") {
            Action::BailOut
        } else {
            Action::Exit
        };
        let seat = if key.contains("pass") {
            Some(Seat::FrontPassenger)
        } else if key.contains("rear driver") {
            Some(Seat::RearDriver)
        } else if key.contains("driver") {
            Some(Seat::Driver)
        } else {
            None
        };
        let height = if key.ends_with(" low") {
            Some(Height::Low)
        } else if key.ends_with(" med") {
            Some(Height::Medium)
        } else if key.ends_with(" high") {
            Some(Height::High)
        } else {
            None
        };
        out.push(ActionKey {
            key,
            seat,
            action,
            height,
        });
    }
    out
}
pub fn action_key_for(seat: Seat, action: Action, h: Height, class: VehicleClass) -> &'static str {
    match action {
        Action::Enter => match seat {
            Seat::Driver => match class {
                VehicleClass::Convertible => "vehicle enter driver conv",
                VehicleClass::Bus => "vehicle enter driver bus",
                _ => match h {
                    Height::Low => "vehicle enter driver low",
                    Height::Medium => "vehicle enter driver med",
                    Height::High => "vehicle enter driver high",
                },
            },
            Seat::RearDriver => match h {
                Height::Low => "vehicle enter rear driver low",
                Height::Medium => "vehicle enter rear driver med",
                Height::High => "vehicle enter rear driver high",
            },
            _ => match h {
                Height::Low => "vehicle enter pass low",
                Height::Medium => "vehicle enter pass med",
                Height::High => "vehicle enter pass high",
            },
        },
        Action::Exit => {
            if seat.is_driver() {
                match h {
                    Height::Low => "vehicle exit driver low",
                    Height::Medium => "vehicle exit driver med",
                    Height::High => "vehicle exit driver high",
                }
            } else {
                match h {
                    Height::Low => "vehicle exit pass low",
                    Height::Medium => "vehicle exit pass med",
                    Height::High => "vehicle exit pass high",
                }
            }
        }
        Action::BailOut => {
            if seat.is_driver() {
                "vehicle exit dive driver"
            } else {
                "vehicle exit dive pass"
            }
        }
        _ => "vehicle enter driver low",
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trigger_frames_are_verified() {
        assert_eq!(DRIVER_HIGH_TRIGGERS[1].frame, 30);
        assert_eq!(DRIVER_MED_TRIGGERS[1].frame, 23);
    }
    #[test]
    fn catalog_covers_every_verified_action() {
        let c = catalog();
        assert_eq!(c.len(), VERIFIED_ACTION_KEYS.len());
        assert!(c.iter().any(|a| a.key == "vehicle exit overturned"));
    }
    #[test]
    fn key_selection_is_seat_aware() {
        assert_eq!(
            action_key_for(Seat::Driver, Action::Enter, Height::High, VehicleClass::Car),
            "vehicle enter driver high"
        );
        assert_eq!(
            action_key_for(
                Seat::FrontPassenger,
                Action::BailOut,
                Height::Low,
                VehicleClass::Car
            ),
            "vehicle exit dive pass"
        );
    }
}
