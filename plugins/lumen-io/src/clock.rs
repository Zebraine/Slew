use crate::{known, model::*};
use logisim_plugin_api::{Properties, Shape, Signal};
use zerocopy::{
    FromBytes, Immutable, IntoBytes,
    byteorder::little_endian::{U32, U64},
};

#[derive(Default, FromBytes, IntoBytes, Immutable)]
#[repr(C)]
pub struct Clock {
    cycles: U64,
    // An override is tied to the base property in effect when the action ran.
    base: U32,
    offset: U32,
}

fn base(p: &Properties) -> u32 {
    p["base_epoch"].parse::<i64>().expect("validated epoch") as u32
}

impl Clock {
    pub fn tick(&mut self, p: &Properties) -> bool {
        let old = self.cycles.get();
        self.cycles.set(old.wrapping_add(1));
        let edited = self.base.get() != base(p) && self.offset.get() != 0;
        if edited {
            self.offset.set(0);
        }
        edited || old / 1000 != self.cycles.get() / 1000
    }
    pub fn set_epoch(&mut self, p: &Properties, arg: &str) -> Result<(), String> {
        let epoch = arg
            .parse::<u32>()
            .map_err(|_| "Expected unsigned Unix seconds.")?;
        self.base.set(base(p));
        self.offset.set(
            epoch
                .wrapping_sub(self.base.get())
                .wrapping_sub((self.cycles.get() / 1_000_000) as u32),
        );
        Ok(())
    }
    pub fn outputs(&self, p: &Properties, i: &[Signal], no_graphics: bool) -> (u32, Vec<Shape>) {
        let uptime = self.cycles.get() / 1000;
        let mut epoch = base(p);
        if epoch == self.base.get() {
            epoch = epoch.wrapping_add(self.offset.get());
        }
        epoch = epoch.wrapping_add((uptime / 1000) as u32);
        let value = match (known(i[2]), known(i[3])) {
            (Some(1), Some(0)) => uptime as u32,
            (Some(1), Some(1)) => epoch,
            _ => 0,
        };
        if no_graphics {
            return (value, vec![]);
        }
        (
            value,
            vec![
                text(54, 28, 10, MUTED, "UTC"),
                text(54, 45, 12, WHITE, date(epoch)),
                text(54, 69, 10, MUTED, "Uptime"),
                text(54, 86, 11, MINT, format!("{uptime} ms")),
            ],
        )
    }
}

// A 32-bit Unix timestamp spans 1970–2106, including the non-leap year 2100.
fn date(epoch: u32) -> String {
    let mut days = epoch / 86400;
    let mut year = 1970;
    let leap = |y: u32| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    loop {
        let length = 365 + u32::from(leap(year));
        if days < length {
            break;
        }
        year += 1;
        days -= length;
    }
    let mut month = 1;
    for length in [
        31,
        28 + u32::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ] {
        if days < length {
            break;
        }
        month += 1;
        days -= length;
    }
    format!(
        "{year:04}-{month:02}-{:02} {:02}:{:02}:{:02}",
        days + 1,
        epoch / 3600 % 24,
        epoch / 60 % 60,
        epoch % 60
    )
}
