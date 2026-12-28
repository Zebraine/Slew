//! Resolve each world axis independently, retaining half units until explicit rounding.
use super::connect::{Port, Target};
use super::*;
use crate::project::schema::COORD_LIMIT;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expression {
    of: Target,
    #[serde(default, deserialize_with = "crate::supplied")]
    feature: Option<String>,
    #[serde(default, deserialize_with = "crate::supplied")]
    port: Option<Port>,
    #[serde(default)]
    delta: i32,
    #[serde(rename = "self", default, deserialize_with = "crate::supplied")]
    attachment: Option<String>,
    #[serde(default, deserialize_with = "crate::supplied")]
    self_port: Option<Port>,
    snap: Option<String>,
}

fn coord(p: Point, x: bool) -> i64 {
    i64::from(if x { p.x } else { p.y }) * 2
}

fn feature(c: &Component, x: bool, name: Option<&str>, port: Option<&Port>) -> Result<i64> {
    match (name, port) {
        (None, Some(port)) => Ok(coord(c.ports()[port.resolve(c)?.1], x)),
        (Some("anchor"), None) => Ok(coord(c.position, x)),
        (Some(name), None) => {
            let (object, side) = name
                .split_once('.')
                .ok_or_else(|| invalid("Expected a bounds or visual feature."))?;
            let (min, max) = match object {
                "bounds" => c.grid_bounds(),
                "visual" => c.visual_bounds(),
                _ => return Err(invalid("Expected bounds or visual.")),
            };
            match (x, side) {
                (true, "left") | (false, "top") => Ok(coord(min, x)),
                (true, "right") | (false, "bottom") => Ok(coord(max, x)),
                (true, "center_x") | (false, "center_y") => Ok((coord(min, x) + coord(max, x)) / 2),
                _ => Err(invalid("Feature does not belong to this axis.")),
            }
        }
        _ => Err(invalid("Specify exactly one feature or port.")),
    }
}

pub(super) fn invalid_axis(p: Point) -> (&'static str, i32) {
    if p.x % 10 != 0 || p.x.unsigned_abs() > COORD_LIMIT as u32 {
        ("x", p.x)
    } else {
        ("y", p.y)
    }
}

pub(super) fn limits(e: &mut Error, axis: &str, raw: i64) {
    let lower = raw.div_euclid(20) * 10;
    let upper = lower + if raw.rem_euclid(20) == 0 { 0 } else { 10 };
    let limit = i64::from(COORD_LIMIT);
    e.details["axis"] = axis.into();
    e.details["coordinate"] = json!(raw as f64 / 2.);
    e.details["nearest"] = json!([lower.clamp(-limit, limit), upper.clamp(-limit, limit)]);
    e.details["limit"] = COORD_LIMIT.into();
}

pub(super) struct Axes<'a> {
    project: &'a Project,
    owner: Id,
    aliases: &'a Aliases,
    pub reports: Vec<Value>,
    pub prefix: String,
}

impl<'a> Axes<'a> {
    pub fn new(project: &'a Project, owner: Id, aliases: &'a Aliases) -> Self {
        Self {
            project,
            owner,
            aliases,
            reports: vec![],
            prefix: String::new(),
        }
    }
    fn resolve(
        &mut self,
        axis: &str,
        v: &Value,
        part: Option<&Component>,
        field: &str,
    ) -> Result<i32> {
        let x = axis == "x";
        let result = (|| {
            let (target, offset, snap) = if v.is_object() {
                let expr = Expression::deserialize(v).map_err(Error::invalid)?;
                let c = expr
                    .of
                    .component(self.project, self.owner, self.aliases, false)?;
                self.aliases.resolved(
                    self.owner,
                    c.id,
                    Role::Read,
                    &format!("{}{field}.{axis}.of", self.prefix),
                );
                let target = feature(c, x, expr.feature.as_deref(), expr.port.as_ref())?
                    + i64::from(expr.delta) * 2;
                let offset = if expr.attachment.is_some() || expr.self_port.is_some() {
                    let part = part
                        .ok_or_else(|| invalid("Self attachment requires component placement."))?;
                    feature(part, x, expr.attachment.as_deref(), expr.self_port.as_ref())?
                        - coord(part.position, x)
                } else {
                    0
                };
                (target, offset, expr.snap)
            } else {
                // Preserve the rejected value even if it cannot fit a host Point.
                if (v.is_u64() || v.is_i64())
                    && v.as_i64().and_then(|n| i32::try_from(n).ok()).is_none()
                {
                    let mut e = invalid("Coordinate outside the supported grid.");
                    let edge = if v.as_i64().is_some_and(|n| n < 0) {
                        -COORD_LIMIT
                    } else {
                        COORD_LIMIT
                    };
                    e.details = json!({"reason":"out_of_range","coordinate":v,"nearest":[edge,edge],"limit":COORD_LIMIT});
                    return Err(e);
                }
                (
                    i64::from(i32::deserialize(v).map_err(Error::invalid)?) * 2,
                    0,
                    None,
                )
            };
            let raw = target - offset;
            let rounded = match snap.as_deref() {
                None | Some("none") => raw,
                Some("ceil") => -(-raw).div_euclid(20) * 20,
                Some("floor") => raw.div_euclid(20) * 20,
                Some("nearest") => (raw + 10).div_euclid(20) * 20,
                _ => return Err(invalid("Use ceil, floor, nearest or none for snap.")),
            };
            let outside = rounded.abs() > 2 * i64::from(COORD_LIMIT);
            if outside || rounded % 20 != 0 {
                let mut e = invalid("Expected a coordinate on the supported 10-unit grid.");
                e.details["reason"] = if outside { "out_of_range" } else { "off_grid" }.into();
                limits(&mut e, axis, raw);
                return Err(e);
            }
            if v.is_object() {
                self.reports.push(json!({"field":field,"axis":axis,"anchor":rounded/2,"target":target as f64/2.,
                    "achieved":(rounded+offset) as f64/2.,"rounding_delta":(rounded-raw) as f64/2.}));
            }
            Ok((rounded / 2) as i32)
        })();
        result.map_err(|mut e| {
            e.details["axis"] = axis.into();
            e.details["field_path"] = format!("{field}.{axis}").into();
            e.details["circuit"] = self.owner.into();
            e
        })
    }

    pub fn point(&mut self, value: &Value, part: Option<&Component>, field: &str) -> Result<Point> {
        let (x, y) = match value {
            Value::Array(p) if p.len() == 2 && p.iter().all(Value::is_number) => (&p[0], &p[1]),
            Value::Object(obj)
                if obj.len() == 2 && obj.contains_key("x") && obj.contains_key("y") =>
            {
                (&obj["x"], &obj["y"])
            }
            _ => {
                let mut e = Error::invalid("Expected [x,y] or an object with both x and y.");
                e.details["field_path"] = field.into();
                return Err(e);
            }
        };
        Ok(Point::new(
            self.resolve("x", x, part, field)?,
            self.resolve("y", y, part, field)?,
        ))
    }
    pub fn guide(&mut self, v: &mut Value, field: &str) -> Result<()> {
        // This method receives undecoded guides, including oversized literals.
        if v.as_array()
            .is_some_and(|pair| pair.len() == 2 && pair.iter().all(Value::is_number))
        {
            self.point(v, None, field)?;
        } else if let Some(obj) = v.as_object_mut() {
            if obj.len() == 2 && obj.contains_key("x") && obj.contains_key("y") && field != "trunk"
            {
                *v = json!(super::super::point(self.point(v, None, field)?));
            } else if obj.len() == 1 {
                for key in ["x", "y"] {
                    if let Some(expr) = obj.get_mut(key)
                        && (expr.is_object() || expr.is_number())
                    {
                        *expr = self.resolve(key, expr, None, field)?.into();
                    }
                }
            }
        }
        Ok(())
    }

    pub fn record(self, change: &mut Value) {
        if !self.reports.is_empty() {
            change["alignment"] = self.reports.into();
        }
    }
}
