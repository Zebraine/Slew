//! Ordered lanes are ordinary guided requests after resolving the batch.
use super::*;
use slew_core::{GRID, layout::COORD_LIMIT};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum BundleAxis {
    Vertical,
    Horizontal,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum BundleMode {
    #[default]
    Manhattan,
    Direct,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Bundle {
    axis: BundleAxis,
    coordinate: i32,
    #[serde(default = "default_pitch")]
    pitch: i32,
    #[serde(default)]
    corner: RouteCorner,
    #[serde(default)]
    mode: BundleMode,
    nets: Vec<Net>,
}

fn default_pitch() -> i32 {
    GRID
}

#[derive(Clone, Copy)]
pub(super) struct Lane {
    bundle: usize,
    index: usize,
    coordinate: i32,
    axis: BundleAxis,
    corner: RouteCorner,
    mode: BundleMode,
}

impl Lane {
    pub(super) fn path(self) -> String {
        format!("bundles[{}].nets[{}]", self.bundle, self.index)
    }

    pub(super) fn record(self, value: &mut Value) {
        value["bundle_index"] = self.bundle.into();
        value["lane_index"] = self.index.into();
        value["lane_coordinate"] = self.coordinate.into();
    }

    pub(super) fn attribute(self, e: &mut Error, index: usize) {
        self.record(&mut e.details);
        if let Some(field) = e.details["field_path"].as_str()
            && let Some(suffix) = field.strip_prefix(&format!("nets[{index}]."))
        {
            let path = if suffix.starts_with("trunk") && e.details["waypoint_index"].is_number() {
                suffix.replacen("trunk", "waypoints", 1)
            } else {
                suffix.to_owned()
            };
            e.details["field_path"] = format!("{}.{path}", self.path()).into();
        }
    }

    pub(super) fn guide(
        self,
        options: &GuideOptions,
        style: Style,
        name: Option<&str>,
    ) -> Result<RouteGuide> {
        for (field, conflict) in [
            ("style", style == Style::Tunnel),
            ("name", name.is_some()),
            ("trunk", options.trunk.is_some()),
            ("route_mode", options.route_mode.is_some()),
            ("corner", options.corner.is_some()),
        ] {
            if conflict {
                return Err(field_error(
                    field,
                    "A bundle defines the wire trunk, mode and corner for all lanes.",
                ));
            }
        }
        Ok(RouteGuide {
            trunk: Some(match self.axis {
                BundleAxis::Vertical => RouteTrunk::X(self.coordinate),
                BundleAxis::Horizontal => RouteTrunk::Y(self.coordinate),
            }),
            mode: match self.mode {
                BundleMode::Manhattan => RouteMode::Guided,
                BundleMode::Direct => RouteMode::Direct,
            },
            corner: self.corner,
            waypoints: vec![],
        })
    }
}

impl Bundle {
    pub(super) fn append<'a>(&'a self, bundle: usize, inputs: &mut Vec<Input<'a>>) -> Result<()> {
        let error =
            |key: &str, message: &str| field_error(&format!("bundles[{bundle}].{key}"), message);
        if !(1..=64).contains(&self.nets.len()) {
            return Err(error("nets", "Supply 1 to 64 ordered nets per bundle."));
        }
        if self.pitch == 0 || self.pitch % GRID != 0 || !(-500..=500).contains(&self.pitch) {
            return Err(error(
                "pitch",
                "Use nonzero grid spacing between -500 and 500.",
            ));
        }
        if self.coordinate % GRID != 0 || !(-COORD_LIMIT..=COORD_LIMIT).contains(&self.coordinate) {
            return Err(error(
                "coordinate",
                "Use a grid coordinate within ±1000000.",
            ));
        }
        for (index, net) in self.nets.iter().enumerate() {
            let coordinate = self.coordinate + index as i32 * self.pitch;
            let lane = Lane {
                bundle,
                index,
                coordinate,
                axis: self.axis,
                corner: self.corner,
                mode: self.mode,
            };
            if !(-COORD_LIMIT..=COORD_LIMIT).contains(&coordinate) {
                let mut e = error("coordinate", "Lane coordinate outside ±1000000.");
                lane.record(&mut e.details);
                return Err(e);
            }
            inputs.push(net.input(Some(lane)));
        }
        Ok(())
    }
}
