// SPDX-License-Identifier: Apache-2.0
//! Handling parameters from `vehicles.xtbl`, resolved through
//! `vehicle_groups.xtbl` (record named by `<Group>`) and `vehicle_defaults.xtbl`
//! (single `<Defaults>` record). Lookup order per field: vehicle, group,
//! defaults (VERIFIED field names; the inheritance order is the natural reading
//! of the tables, GUESSED, not traced in game code). Axles: per index, vehicle axle
//! fields override the group's axle with the same index; missing fields fall
//! back to the defaults' `<Axles>` (which use `Spring_Length` etc. without the
//! `Wheel_` prefix). Units are raw table values (mass in kg, speeds in m/s?,
//! angles in degrees, torque/spring scales unknown: see [`crate::sim`]).

use sr_tables::TableSet;
use sr_tables::xml::{Element, parse_f32};

use crate::{Error, Result};

#[derive(Clone, Debug, Default)]
pub struct AxleParams {
    pub name: String,
    pub steers: bool,
    pub handbrake: bool,
    pub reverse_steer: bool,
    /// Share of the engine torque (0 = not driven).
    pub engine_torque: f32,
    pub friction: f32,
    pub max_friction: f32,
    pub braking_torque: f32,
    pub spring_length: f32,
    pub spring_strength: f32,
    pub damp_compression: f32,
    pub damp_expansion: f32,
}

#[derive(Clone, Debug, Default)]
pub struct EngineParams {
    pub torque: f32,
    pub min_rpm: f32,
    pub opt_rpm: f32,
    pub max_rpm: f32,
    pub min_rpm_torque_factor: f32,
    pub max_rpm_torque_factor: f32,
    pub min_rpm_resistance: f32,
    pub opt_rpm_resistance: f32,
    pub max_rpm_resistance: f32,
    pub nitro_capable: bool,
}

#[derive(Clone, Debug, Default)]
pub struct TransmissionParams {
    pub gear_ratios: Vec<f32>,
    pub downshift_rpms: Vec<f32>,
    pub upshift_rpm: f32,
    pub diff_ratio: f32,
    pub reverse_ratio: f32,
    pub clutch_slip_rpm: f32,
    pub clutch_delay: f32,
}

#[derive(Clone, Debug, Default)]
pub struct SteeringParams {
    /// Degrees.
    pub max_angle: f32,
    pub max_speed_steering: f32,
    pub wheel_max_speed: f32,
    pub wheel_max_return_speed: f32,
    /// drive35: Steering_Wheel_Damp_Angle / Steering_Wheel_Return_Damp_Angle (degrees): the wheel slows
    /// down inside this angle of its target.
    pub wheel_damp_angle: f32,
    pub wheel_return_damp_angle: f32,
}

/// motion12: retail vehicle camera record (VERIFIED field names/defaults: vehicle_defaults.xtbl).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleCameraParams {
    pub lookat: [f32; 3],
    pub follow_distance: f32,
    pub follow_height: f32,
    pub secondary_lookat: [f32; 3],
    pub secondary_distance: f32,
    pub secondary_height: f32,
    pub fov_scale: f32,
}

impl Default for VehicleCameraParams {
    fn default() -> Self {
        Self { lookat: [0.0, 1.0, 0.0], follow_distance: 7.5, follow_height: 0.5, secondary_lookat: [0.0; 3], secondary_distance: 0.0, secondary_height: 0.0, fov_scale: 1.0 }
    }
}

#[derive(Clone, Debug, Default)]
pub struct HandlingParams {
    pub name: String,
    pub display_name: String,
    pub group: String,
    pub special_type: String,
    pub mass: f32,
    pub max_speed: f32,
    pub max_speed_nitro: Option<f32>,
    pub hitpoints: Option<f32>,
    pub center_of_mass_y: f32,
    pub center_of_mass_z: f32,
    pub viscosity_friction: f32,
    pub roll_torque_factor: f32,
    pub pitch_torque_factor: f32,
    pub yaw_torque_factor: f32,
    pub roll_unit_inertia: f32,
    pub pitch_unit_inertia: f32,
    pub yaw_unit_inertia: f32,
    pub extra_steering_torque: f32,
    pub wheel_mass: f32,
    pub engine: EngineParams,
    pub transmission: TransmissionParams,
    pub steering: SteeringParams,
    pub axles: Vec<AxleParams>,
    pub air_density: f32,
    pub frontal_area: f32,
    pub drag_coefficient: f32,
    pub lift_coefficient: f32,
    pub extra_gravity: f32,
    pub normal_spin_damping: f32,
    pub collision_spin_damping: f32,
    pub collision_spin_threshold: f32,
    pub drifting_conserve_speed: f32,
    /// drive178: `Drifting_Possible` / `Burnout_Possible` (vehicles.xtbl, default Yes).
    pub drifting_possible: bool,
    pub burnout_possible: bool,
    /// drive53: retail AI_Max_Braking_Decel / AI_Max_Radial_Accel (m/s2). Non-round per car (standard08 11.41 /
    /// 23.0, police01 13.93 / 29.6) = look MEASURED from the retail physics; handling53 calibrates to them.
    pub ai_max_braking_decel: Option<f32>,
    pub ai_max_radial_accel: Option<f32>,
    pub lod_distances: Vec<f32>,
    /// motion12: retail chase camera (vehicles.xtbl -> group -> vehicle_defaults): look-at offset from the
    /// vehicle position, follow distance and height (the "near" camera) and the user-selectable secondary set.
    pub camera: VehicleCameraParams,
}

struct Chain<'a> {
    levels: [Option<&'a Element>; 3],
}

impl Chain<'_> {
    fn f(&self, path: &str) -> Option<f32> {
        self.levels.iter().flatten().find_map(|e| e.f32_at(path))
    }
    fn f_or(&self, path: &str, default: f32) -> f32 {
        self.f(path).unwrap_or(default)
    }
    fn b(&self, path: &str) -> Option<bool> {
        self.levels.iter().flatten().find_map(|e| e.bool_at(path))
    }
    fn s(&self, path: &str) -> String {
        self.levels
            .iter()
            .flatten()
            .find_map(|e| e.text_at(path).filter(|t| !t.is_empty()))
            .unwrap_or_default()
            .to_owned()
    }
    fn list(&self, path: &str) -> Vec<f32> {
        self.levels
            .iter()
            .flatten()
            .find_map(|e| e.path(path).filter(|l| !l.children.is_empty()))
            .map(|l| l.children.iter().filter_map(|c| parse_f32(&c.text)).collect())
            .unwrap_or_default()
    }
}

impl HandlingParams {
    /// Resolve one `<Vehicle>` record.
    pub fn resolve(vehicle: &Element, group: Option<&Element>, defaults: Option<&Element>) -> Self {
        let c = Chain { levels: [Some(vehicle), group, defaults] };
        let d = defaults;
        let dax = |name: &str, fallback: f32| d.and_then(|d| d.f32_at(&format!("Axles/{name}"))).unwrap_or(fallback);
        // Per axle index: vehicle axle, then the group's axle with the same
        // index, then the defaults (VERIFIED needed: e.g. car_4dr_police01's
        // axles only override braking/engine torque; steering comes from the
        // "Car - standard" group).
        fn axle_list(e: Option<&Element>) -> Vec<&Element> {
            e.and_then(|e| e.path("Axles")).map(|a| a.children_named("Axle").collect()).unwrap_or_default()
        }
        let va = axle_list(Some(vehicle));
        let ga = axle_list(group);
        let n = va.len().max(ga.len());
        let axles = (0..n)
            .map(|i| {
                let lv = [va.get(i).copied(), ga.get(i).copied()];
                let f = |name: &str| lv.iter().flatten().find_map(|x| x.f32_at(name));
                let b = |name: &str| lv.iter().flatten().find_map(|x| x.bool_at(name)).unwrap_or(false);
                AxleParams {
                    name: lv.iter().flatten().find_map(|x| x.text_at("Name")).unwrap_or_default().to_owned(),
                    steers: b("Wheel_Does_Steer"),
                    handbrake: b("Wheel_Does_Handbrake"),
                    reverse_steer: b("Wheel_Reverse_Steer"),
                    engine_torque: f("Wheel_Engine_Torque").unwrap_or(0.0),
                    friction: f("Wheel_Friction").unwrap_or_else(|| dax("Wheel_Friction", 2.5)),
                    max_friction: f("Wheel_Max_Friction").unwrap_or_else(|| dax("Wheel_Max_Friction", 5.0)),
                    braking_torque: f("Wheel_Braking_Torque").unwrap_or_else(|| dax("Wheel_Braking_Torque", 4500.0)),
                    spring_length: f("Wheel_Spring_Length").unwrap_or_else(|| dax("Spring_Length", 0.35)),
                    spring_strength: f("Wheel_Spring_Strength").unwrap_or_else(|| dax("Spring_Strength", 30.0)),
                    damp_compression: f("Wheel_Damp_Comp").unwrap_or_else(|| dax("Spring_Damp_Comp", 3.0)),
                    damp_expansion: f("Wheel_Damp_Exp").unwrap_or_else(|| dax("Spring_Damp_Exp", 3.0)),
                }
            })
            .collect();
        Self {
            name: c.s("Name"),
            display_name: vehicle.text_at("Display_Name").unwrap_or_default().to_owned(),
            group: vehicle.text_at("Group").unwrap_or_default().to_owned(),
            special_type: vehicle.text_at("Special_Vehicle_Type").unwrap_or_default().to_owned(),
            mass: c.f_or("Mass", 1500.0),
            max_speed: c.f_or("Maximum_Speed", 50.0),
            max_speed_nitro: c.f("Maximum_Speed_With_Nitrous"),
            hitpoints: c.f("Max_Hitpoints").or_else(|| c.f("Hitpoints")),
            center_of_mass_y: c.f_or("Center_Of_Mass_Y_Offset", 0.0),
            center_of_mass_z: c.f_or("Center_of_Mass_Z_Offset", 0.0),
            viscosity_friction: c.f_or("Viscosity_Friction", 0.05),
            roll_torque_factor: c.f_or("Roll_Torque_Factor", 0.25),
            pitch_torque_factor: c.f_or("Pitch_Torque_Factor", 0.5),
            yaw_torque_factor: c.f_or("Yaw_Torque_Factor", 0.35),
            roll_unit_inertia: c.f_or("Roll_Unit_Inertia", 1.0),
            pitch_unit_inertia: c.f_or("Pitch_Unit_Inertia", 1.0),
            yaw_unit_inertia: c.f_or("Yaw_Unit_Inertia", 1.0),
            extra_steering_torque: c.f_or("Extra_Steering_Torque", 0.0),
            wheel_mass: c.f("Wheel_Mass").or_else(|| c.f("Axles/Wheel_Mass")).unwrap_or(30.0),
            engine: EngineParams {
                torque: c.f_or("Engine/Torque", 400.0),
                min_rpm: c.f_or("Engine/Min_RPM", 1000.0),
                opt_rpm: c.f_or("Engine/Opt_RPM", 5500.0),
                max_rpm: c.f_or("Engine/Max_RPM", 7500.0),
                min_rpm_torque_factor: c.f_or("Engine/Min_RPM_Torque_Factor", 0.8),
                max_rpm_torque_factor: c.f_or("Engine/Max_RPM_Torque_Factor", 0.8),
                min_rpm_resistance: c.f_or("Engine/Min_RPM_Resistance", 0.05),
                opt_rpm_resistance: c.f_or("Engine/Opt_RPM_Resistance", 0.1),
                max_rpm_resistance: c.f_or("Engine/Max_RPM_Resistance", 0.3),
                nitro_capable: c.b("Engine/Nitro_Capable").unwrap_or(false),
            },
            transmission: TransmissionParams {
                gear_ratios: c.list("Transmission/Gear_Ratios"),
                downshift_rpms: c.list("Transmission/Downshift_RPMs"),
                upshift_rpm: c.f_or("Transmission/Upshift_RPM", 6500.0),
                diff_ratio: c.f_or("Transmission/Diff_Gear_Ratio", 5.5),
                reverse_ratio: c.f_or("Transmission/Reverse_Gear_Ratio", 1.0),
                clutch_slip_rpm: c.f_or("Transmission/Clutch_Slip_RPM", 2500.0),
                clutch_delay: c.f_or("Transmission/Clutch_Delay", 0.0),
            },
            steering: SteeringParams {
                max_angle: c.f_or("Steering/Max_Steering_Angle", 35.0),
                max_speed_steering: c.f_or("Steering/Max_Speed_Steering", 40.0),
                wheel_max_speed: c.f_or("Steering/Steering_Wheel_Max_Speed", 360.0),
                wheel_max_return_speed: c.f_or("Steering/Steering_Wheel_Max_Return_Speed", 540.0),
                wheel_damp_angle: c.f_or("Steering/Steering_Wheel_Damp_Angle", 25.0), // drive35
                wheel_return_damp_angle: c.f_or("Steering/Steering_Wheel_Return_Damp_Angle", 25.0), // drive35
            },
            axles,
            air_density: c.f_or("Aerodynamics/Air_Density", 1.3),
            frontal_area: c.f_or("Aerodynamics/Frontal_Area", 1.0),
            drag_coefficient: c.f_or("Aerodynamics/Drag_Coefficient", 0.7),
            lift_coefficient: c.f_or("Aerodynamics/Lift_Coefficient", -0.3),
            extra_gravity: c.f_or("Aerodynamics/Extra_Gravity", 0.0),
            normal_spin_damping: c.f_or("Angular_Damping/Normal_Spin_Damping", 1.0),
            collision_spin_damping: c.f_or("Angular_Damping/Collision_Spin_Damping", 5.0),
            collision_spin_threshold: c.f_or("Angular_Damping/Collision_Spin_Threshold", 230.0),
            drifting_conserve_speed: c.f_or("Drifting_Conserve_Speed_Factor", if crate::sim::handl178() != 0 { 1.0 } else { 0.0 }), // drive178: exe default 1 (sub_82570CA0), old 0
            drifting_possible: !c.s("Drifting_Possible").trim().eq_ignore_ascii_case("no"), // drive178
            burnout_possible: !c.s("Burnout_Possible").trim().eq_ignore_ascii_case("no"),
            ai_max_braking_decel: c.f("AI_Max_Braking_Decel"), // drive53
            ai_max_radial_accel: c.f("AI_Max_Radial_Accel"), // drive53
            lod_distances: c.list("LODs"),
            camera: VehicleCameraParams { // motion12
                lookat: [c.f_or("Lookat_Offset/X", 0.0), c.f_or("Lookat_Offset/Y", 1.0), c.f_or("Lookat_Offset/Z", 0.0)],
                follow_distance: c.f_or("Follow_Distance", 7.5),
                follow_height: c.f_or("Follow_Height", 0.5),
                secondary_lookat: [c.f_or("Secondary_Lookat_Offset/X", 0.0), c.f_or("Secondary_Lookat_Offset/Y", 0.0), c.f_or("Secondary_Lookat_Offset/Z", 0.0)],
                secondary_distance: c.f_or("Secondary_Follow_Distance", 0.0),
                secondary_height: c.f_or("Secondary_Follow_Height", 0.0),
                fov_scale: c.f_or("camera_fov_scale", 1.0),
            },
        }
    }

    /// drive53: overlay an SR2 retail row (SR2 `<name>_veh.xtbl` over its vehicle_groups row; same Havok
    /// vehicle-kit field names and ranges as SR1) on these params. Fields SR2 does not give keep their value.
    pub fn apply_sr2(&mut self, h: &sr_formats::sr2_tables::Sr2Handling) {
        let set = |dst: &mut f32, v: Option<f32>| if let Some(v) = v.filter(|v| v.is_finite()) { *dst = v };
        set(&mut self.mass, h.mass.filter(|m| *m > 100.0));
        set(&mut self.max_speed, h.max_speed.filter(|v| *v > 1.0));
        if h.max_speed_nitrous.is_some() { self.max_speed_nitro = h.max_speed_nitrous; }
        set(&mut self.engine.torque, h.torque.filter(|v| *v > 1.0));
        set(&mut self.engine.min_rpm, h.min_rpm);
        set(&mut self.engine.opt_rpm, h.opt_rpm);
        set(&mut self.engine.max_rpm, h.max_rpm);
        if self.engine.opt_rpm <= self.engine.min_rpm { self.engine.opt_rpm = self.engine.min_rpm + 500.0; }
        if self.engine.max_rpm <= self.engine.opt_rpm { self.engine.max_rpm = self.engine.opt_rpm + 500.0; }
        self.transmission.upshift_rpm = self.transmission.upshift_rpm.min(self.engine.max_rpm * 0.95);
        set(&mut self.steering.max_angle, h.max_steering_angle);
        set(&mut self.steering.max_speed_steering, h.max_speed_steering);
        set(&mut self.center_of_mass_y, h.center_of_mass_y);
        set(&mut self.viscosity_friction, h.viscosity_friction);
        set(&mut self.yaw_torque_factor, h.yaw_torque_factor);
        set(&mut self.roll_torque_factor, h.roll_torque_factor);
        set(&mut self.pitch_torque_factor, h.pitch_torque_factor);
        set(&mut self.extra_gravity, h.extra_gravity);
        set(&mut self.transmission.diff_ratio, h.diff_gear_ratio.filter(|v| *v > 0.1));
        if !h.gear_ratios.is_empty() { self.transmission.gear_ratios = h.gear_ratios.clone(); }
        if h.max_hitpoints.is_some() { self.hitpoints = h.max_hitpoints; }
        self.ai_max_braking_decel = h.ai_max_braking_decel.or(self.ai_max_braking_decel);
        self.ai_max_radial_accel = h.ai_max_radial_accel.or(self.ai_max_radial_accel);
        if !h.axles.is_empty() {
            let base = self.axles.clone();
            self.axles = h
                .axles
                .iter()
                .enumerate()
                .map(|(i, a)| {
                    let mut x = base.get(i).or(base.last()).cloned().unwrap_or_default();
                    if !a.name.is_empty() { x.name = a.name.clone(); }
                    if let Some(b) = a.steers { x.steers = b; }
                    if let Some(b) = a.handbrake { x.handbrake = b; }
                    set(&mut x.engine_torque, a.engine_torque);
                    set(&mut x.friction, a.friction);
                    set(&mut x.max_friction, a.max_friction);
                    set(&mut x.braking_torque, a.braking_torque);
                    set(&mut x.spring_length, a.spring_length);
                    set(&mut x.spring_strength, a.spring_strength);
                    set(&mut x.damp_compression, a.damp_comp);
                    set(&mut x.damp_expansion, a.damp_exp);
                    x
                })
                .collect();
        }
    }

    /// drive53: SR2 steering-wheel rates. Retail SR2 vehicle_groups.xtbl (identical to SR1 _work/xtbl_all
    /// vehicle_groups.xtbl) gives per group Steering_Wheel_Max_Speed / Max_Return_Speed / Damp_Angle /
    /// Return_Damp_Angle (deg/s, deg); vehicle_defaults 360/540/20/10. A `_veh` record's own `<Steering>` values win.
    /// Without this every SR2 car used the SR1 car_4dr_standard08 record's 540/720.
    pub fn apply_sr2_steering(&mut self, group: &str, raw: Option<&sr_formats::sr2_tables::XElem>) {
        const G: [(&str, [f32; 4]); 10] = [
            ("SUV", [180.0, 270.0, 40.0, 40.0]),
            ("Car - standard", [180.0, 270.0, 25.0, 25.0]),
            ("Van/Minivan", [140.0, 220.0, 30.0, 30.0]),
            ("Truck - big (semi cab)", [120.0, 180.0, 40.0, 40.0]),
            ("Station Wagon", [140.0, 240.0, 30.0, 30.0]),
            ("Truck - small (pickups)", [180.0, 270.0, 25.0, 25.0]),
            ("Car - sports", [220.0, 270.0, 20.0, 20.0]),
            ("Car - big domestic", [180.0, 270.0, 30.0, 30.0]),
            ("Car - compact", [360.0, 540.0, 20.0, 10.0]),
            ("Car - luxury", [240.0, 300.0, 30.0, 30.0]),
        ];
        let d = G.iter().find(|(n, _)| n.eq_ignore_ascii_case(group)).map_or([360.0, 540.0, 20.0, 10.0], |(_, v)| *v);
        // drive178: the SR2 record's own drift / burnout fields (not the SR1 template's), exe default Yes.
        let t = |p: &str| raw.and_then(|r| r.at(p)).map(|e| e.text().to_owned());
        if raw.is_some() && crate::sim::handl178() != 0 {
            self.drifting_possible = !t("Drifting_Possible").is_some_and(|v| v.eq_ignore_ascii_case("no"));
            self.burnout_possible = !t("Burnout_Possible").is_some_and(|v| v.eq_ignore_ascii_case("no"));
            if let Some(v) = raw.and_then(|r| r.f32("Drifting_Conserve_Speed_Factor")) { self.drifting_conserve_speed = v; }
            if let Some(v) = raw.and_then(|r| r.f32("Transmission/Clutch_Delay")) { self.transmission.clutch_delay = v; }
        }
        let f = |p: &str, def: f32| raw.and_then(|r| r.f32(p)).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(def);
        self.steering.wheel_max_speed = f("Steering/Steering_Wheel_Max_Speed", d[0]);
        self.steering.wheel_max_return_speed = f("Steering/Steering_Wheel_Max_Return_Speed", d[1]);
        self.steering.wheel_damp_angle = f("Steering/Steering_Wheel_Damp_Angle", d[2]);
        self.steering.wheel_return_damp_angle = f("Steering/Steering_Wheel_Return_Damp_Angle", d[3]);
    }

    /// Every vehicle in `vehicles.xtbl`, resolved.
    pub fn all(ts: &TableSet) -> Result<Vec<Self>> {
        let v = ts.get("vehicles").map_err(|e| Error::Table(e.to_string()))?;
        let g = ts.get("vehicle_groups").ok();
        let d = ts.get("vehicle_defaults").ok();
        let defaults = d.as_ref().and_then(|d| d.records().first());
        Ok(v
            .records()
            .iter()
            .map(|r| {
                let grp = g.as_ref().and_then(|g| g.get(r.text_at("Group").unwrap_or("")));
                Self::resolve(r, grp, defaults)
            })
            .collect())
    }

    /// One vehicle by name (case-insensitive).
    pub fn get(ts: &TableSet, name: &str) -> Result<Self> {
        Self::all(ts)?
            .into_iter()
            .find(|h| h.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| Error::Table(format!("no vehicle {name}")))
    }

    /// Axle parameters for a wheel on axle `index` (0 = front). Vehicles with
    /// more wheel axles than table axles reuse the last table axle.
    pub fn axle(&self, index: usize) -> AxleParams {
        self.axles
            .get(index)
            .or(self.axles.last())
            .cloned()
            .unwrap_or_default()
    }
}

#[derive(Clone, Debug)]
pub struct SpawnEntry {
    pub name: String,
    pub display_name: String,
    pub group: String,
    pub special_type: String,
    /// `<name>.car_xbox2`
    pub car_file: String,
    /// `<name>.peg_xbox2`
    pub peg_file: String,
}

/// Groups that are not drivable on their own.
const NOT_DRIVABLE: [&str; 4] = ["Trailers", "Truck - trailer", "El Train", "Helicopter"];

/// Drivable cars: vehicles whose `.car_xbox2` exists (per `exists`) and whose
/// group is not a trailer, the elevated train or the helicopter.
pub fn spawn_list(ts: &TableSet, exists: impl Fn(&str) -> bool) -> Result<Vec<SpawnEntry>> {
    Ok(HandlingParams::all(ts)?
        .into_iter()
        .filter(|h| !NOT_DRIVABLE.iter().any(|g| g.eq_ignore_ascii_case(&h.group)))
        .filter(|h| !h.name.to_ascii_lowercase().contains("trailer"))
        .map(|h| SpawnEntry {
            car_file: format!("{}.car_xbox2", h.name),
            peg_file: format!("{}.peg_xbox2", h.name),
            name: h.name,
            display_name: h.display_name,
            group: h.group,
            special_type: h.special_type,
        })
        .filter(|e| exists(&e.car_file))
        .collect())
}
