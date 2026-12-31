// SPDX-License-Identifier: Apache-2.0
//! Traffic-side seat ownership and displaced-driver scheduling.

use super::{PedId, PedSnapshot, Reaction, Seat, Vec3, VehicleId, VehicleSnapshot};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrafficDriver {
    Driving,
    Stopped,
    Fleeing,
    Fighting,
    Chasing,
    Removed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrafficCar {
    pub vehicle: VehicleId,
    pub driver: Option<PedId>,
    pub passengers: [Option<PedId>; 3],
    pub state: TrafficDriver,
    pub destination: Option<Vec3>,
    pub cooldown: f32,
}
impl TrafficCar {
    pub fn new(vehicle: VehicleId, driver: Option<PedId>) -> Self {
        Self {
            vehicle,
            driver,
            passengers: [None; 3],
            state: TrafficDriver::Driving,
            destination: None,
            cooldown: 0.0,
        }
    }
    pub fn occupant(&self, seat: Seat) -> Option<PedId> {
        match seat {
            Seat::Driver => self.driver,
            Seat::FrontPassenger => self.passengers[0],
            Seat::RearDriver => self.passengers[1],
            Seat::RearPassenger => self.passengers[2],
        }
    }
    pub fn set_occupant(&mut self, seat: Seat, ped: Option<PedId>) {
        match seat {
            Seat::Driver => self.driver = ped,
            Seat::FrontPassenger => self.passengers[0] = ped,
            Seat::RearDriver => self.passengers[1] = ped,
            Seat::RearPassenger => self.passengers[2] = ped,
        }
    }
    pub fn remove(&mut self, ped: PedId) {
        if self.driver == Some(ped) {
            self.driver = None;
        }
        for slot in &mut self.passengers {
            if *slot == Some(ped) {
                *slot = None;
            }
        }
    }
    pub fn is_empty(&self) -> bool {
        self.driver.is_none() && self.passengers.iter().all(Option::is_none)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrafficCommand {
    Stop(VehicleId),
    Resume(VehicleId),
    SetBehavior(PedId, TrafficDriver),
    GoTo(PedId, Vec3),
    Attack(PedId, PedId),
    Despawn(PedId),
    Reserve(VehicleId),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrafficEvent {
    Registered(VehicleId),
    DriverRemoved { vehicle: VehicleId, ped: PedId },
    ReactionStarted { ped: PedId, reaction: Reaction },
    DriverReturned { vehicle: VehicleId, ped: PedId },
}

#[derive(Clone, Debug, Default)]
pub struct TrafficController {
    cars: Vec<TrafficCar>,
    events: Vec<TrafficEvent>,
    max_cars: usize,
}
impl TrafficController {
    pub fn new(max_cars: usize) -> Self {
        Self {
            cars: Vec::new(),
            events: Vec::new(),
            max_cars: max_cars.max(1),
        }
    }
    pub fn register(&mut self, car: TrafficCar) -> bool {
        if self.cars.len() >= self.max_cars || self.cars.iter().any(|c| c.vehicle == car.vehicle) {
            return false;
        }
        self.events.push(TrafficEvent::Registered(car.vehicle));
        self.cars.push(car);
        true
    }
    pub fn unregister(&mut self, vehicle: VehicleId) -> Option<TrafficCar> {
        self.cars
            .iter()
            .position(|c| c.vehicle == vehicle)
            .map(|i| self.cars.remove(i))
    }
    pub fn car(&self, id: VehicleId) -> Option<&TrafficCar> {
        self.cars.iter().find(|c| c.vehicle == id)
    }
    pub fn car_mut(&mut self, id: VehicleId) -> Option<&mut TrafficCar> {
        self.cars.iter_mut().find(|c| c.vehicle == id)
    }
    pub fn cars(&self) -> &[TrafficCar] {
        &self.cars
    }
    pub fn take_events(&mut self) -> Vec<TrafficEvent> {
        std::mem::take(&mut self.events)
    }
    pub fn set_driver(&mut self, vehicle: VehicleId, ped: Option<PedId>) -> bool {
        let Some(car) = self.car_mut(vehicle) else {
            return false;
        };
        car.driver = ped;
        car.state = if ped.is_some() {
            TrafficDriver::Driving
        } else {
            TrafficDriver::Stopped
        };
        true
    }
    pub fn displace_driver(
        &mut self,
        vehicle: VehicleId,
        victim: PedSnapshot,
        reaction: Reaction,
        player: PedId,
        vehicle_position: Vec3,
    ) -> Vec<TrafficCommand> {
        let Some(car) = self.car_mut(vehicle) else {
            return Vec::new();
        };
        if car.driver != Some(victim.id) {
            return Vec::new();
        }
        car.driver = None;
        car.state = match reaction {
            Reaction::Flee => TrafficDriver::Fleeing,
            Reaction::FightBack => TrafficDriver::Fighting,
            Reaction::Chase => TrafficDriver::Chasing,
            _ => TrafficDriver::Removed,
        };
        car.destination = Some(vehicle_position);
        let behavior = car.state;
        drop(car);
        self.events.push(TrafficEvent::DriverRemoved {
            vehicle,
            ped: victim.id,
        });
        self.events.push(TrafficEvent::ReactionStarted {
            ped: victim.id,
            reaction,
        });
        let mut out = vec![
            TrafficCommand::Stop(vehicle),
            TrafficCommand::SetBehavior(victim.id, behavior),
        ];
        match reaction {
            Reaction::Flee => out.push(TrafficCommand::GoTo(
                victim.id,
                flee_from(victim.position, vehicle_position),
            )),
            Reaction::FightBack => out.push(TrafficCommand::Attack(victim.id, player)),
            Reaction::Chase => out.push(TrafficCommand::GoTo(victim.id, vehicle_position)),
            _ => out.push(TrafficCommand::Despawn(victim.id)),
        }
        out
    }
    pub fn tick(&mut self, dt: f32, player_position: Vec3) -> Vec<TrafficCommand> {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.25)
        } else {
            0.0
        };
        let mut out = Vec::new();
        for car in &mut self.cars {
            car.cooldown = (car.cooldown - dt).max(0.0);
            if let Some(dest) = car.destination {
                if dest.distance_squared(player_position) > 6400.0
                    && car.state == TrafficDriver::Chasing
                {
                    car.state = TrafficDriver::Removed;
                    if let Some(p) = car.driver {
                        out.push(TrafficCommand::Despawn(p));
                    }
                }
            }
            if car.state == TrafficDriver::Stopped && car.cooldown == 0.0 && car.driver.is_some() {
                car.state = TrafficDriver::Driving;
                out.push(TrafficCommand::Resume(car.vehicle));
            }
        }
        out
    }
    pub fn can_return_to_car(&self, vehicle: VehicleId, ped: PedId, position: Vec3) -> bool {
        self.car(vehicle).is_some_and(|c| {
            c.driver.is_none()
                && c.state == TrafficDriver::Stopped
                && c.destination
                    .is_some_and(|d| d.distance_squared(position) < 9.0)
                && c.passengers.iter().all(|p| *p != Some(ped))
        })
    }
    pub fn return_driver(&mut self, vehicle: VehicleId, ped: PedId) -> bool {
        let Some(c) = self.car_mut(vehicle) else {
            return false;
        };
        if c.driver.is_some() || c.state != TrafficDriver::Stopped {
            return false;
        };
        c.driver = Some(ped);
        c.state = TrafficDriver::Driving;
        c.destination = None;
        self.events
            .push(TrafficEvent::DriverReturned { vehicle, ped });
        true
    }
}
fn flee_from(ped: Vec3, threat: Vec3) -> Vec3 {
    (ped + (ped - threat).horizontal().normalized_or(Vec3 {
        x: 1.0,
        y: 0.0,
        z: 0.0,
    }) * 45.0)
        .horizontal()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registration_deduplicates_and_caps() {
        let mut t = TrafficController::new(1);
        assert!(t.register(TrafficCar::new(VehicleId(1), Some(PedId(2)))));
        assert!(!t.register(TrafficCar::new(VehicleId(1), Some(PedId(3)))));
        assert!(!t.register(TrafficCar::new(VehicleId(2), None)));
    }
    #[test]
    fn displacement_stops_car_and_emits_behavior() {
        let mut t = TrafficController::new(2);
        t.register(TrafficCar::new(VehicleId(1), Some(PedId(2))));
        let p = PedSnapshot {
            id: PedId(2),
            position: Vec3 {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
            alive: true,
            armed: false,
            gang: false,
            courage: 0.0,
        };
        let c = t.displace_driver(VehicleId(1), p, Reaction::Flee, PedId(9), Vec3::ZERO);
        assert_eq!(t.car(VehicleId(1)).unwrap().driver, None);
        assert!(
            c.iter()
                .any(|x| matches!(x, TrafficCommand::GoTo(PedId(2), _)))
        );
    }
    #[test]
    fn rear_and_passenger_slots_are_independent() {
        let mut c = TrafficCar::new(VehicleId(1), None);
        c.set_occupant(Seat::FrontPassenger, Some(PedId(2)));
        c.set_occupant(Seat::RearPassenger, Some(PedId(3)));
        assert_eq!(c.occupant(Seat::FrontPassenger), Some(PedId(2)));
        c.remove(PedId(2));
        assert_eq!(c.occupant(Seat::RearPassenger), Some(PedId(3)));
    }
    #[test]
    fn returning_driver_requires_stopped_empty_driver_seat() {
        let mut t = TrafficController::new(1);
        t.register(TrafficCar::new(VehicleId(1), None));
        assert!(!t.can_return_to_car(VehicleId(1), PedId(2), Vec3::ZERO));
    }
}
