//! Retain both imported buffers and a single damage history across swaps.
use super::super::{FORMAT, check_size, damage};
use anyhow::{Context, Result, ensure};
use smithay::{
    backend::{
        allocator::{
            Modifier,
            dmabuf::{Dmabuf, DmabufFlags},
        },
        renderer::{element::Id, utils::DamageBag},
    },
    utils::{Buffer, Rectangle},
};
use std::os::fd::OwnedFd;

pub(crate) struct GpuFrame {
    pub size: (i32, i32),
    pub id: Id,
    pub damage: DamageBag<i32, Buffer>,
    buffers: [Option<Dmabuf>; 2],
    current: usize,
}

impl GpuFrame {
    pub fn new(size: (i32, i32)) -> Self {
        Self {
            size,
            id: Id::new(),
            damage: DamageBag::default(),
            buffers: [None, None],
            current: 1,
        }
    }

    pub fn update(
        &mut self,
        size: (i32, i32),
        regions: &[[i32; 4]],
        slot: usize,
        stride: Option<u32>,
        modifier: Option<u64>,
        fd: Option<OwnedFd>,
        import: impl FnOnce(&Dmabuf) -> bool,
    ) -> Result<bool> {
        check_size(size.0, size.1)?;
        damage::validate(size, regions)?;
        ensure!(
            size == self.size && slot == (self.current ^ 1),
            "unexpected GPU frame slot"
        );
        match (stride, fd) {
            (Some(stride), Some(fd)) if self.buffers[slot].is_none() => {
                ensure!(
                    (size.0 as u32 * 4..=65536).contains(&stride),
                    "invalid GPU frame stride"
                );
                let modifier = modifier.map_or(Modifier::Linear, Modifier::from);
                let mut builder = Dmabuf::builder(size, FORMAT, modifier, DmabufFlags::empty());
                builder.add_plane(fd, 0, 0, stride);
                let buffer = builder.build().context("invalid GPU buffer")?;
                if !import(&buffer) {
                    return Ok(false);
                }
                self.buffers[slot] = Some(buffer);
            }
            (None, None) if self.buffers[slot].is_some() => {}
            _ => anyhow::bail!("missing or unexpected GPU descriptor"),
        }
        self.damage.add(
            regions
                .iter()
                .map(|&[x, y, w, h]| Rectangle::new((x, y).into(), (w, h).into())),
        );
        self.current = slot;
        Ok(true)
    }

    pub fn buffer(&self) -> &Dmabuf {
        self.buffers[self.current]
            .as_ref()
            .expect("imported GPU frame")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn descriptor() -> Option<OwnedFd> {
        Some(tempfile::tempfile().unwrap().into())
    }

    #[test]
    fn imports_once_per_slot_and_preserves_damage_across_swaps() {
        let size = (800, 480);
        let mut frame = GpuFrame::new(size);
        for slot in [0, 1] {
            assert!(
                frame
                    .update(
                        size,
                        &[[0, 0, 800, 480]],
                        slot,
                        Some(3200),
                        None,
                        descriptor(),
                        |_| true
                    )
                    .unwrap()
            );
        }
        let previous = frame.damage.current_commit();
        assert!(
            frame
                .update(size, &[[4, 5, 6, 7]], 0, None, None, None, |_| panic!(
                    "unexpected import"
                ))
                .unwrap()
        );
        let delta = frame.damage.damage_since(Some(previous)).unwrap();
        assert_eq!(&*delta, &[Rectangle::new((4, 5).into(), (6, 7).into())]);
    }

    #[test]
    fn reject_invalid_frames_before_import_and_keep_the_front_buffer() {
        let size = (800, 480);
        let mut frame = GpuFrame::new(size);
        let damage = [0, 0, 800, 480];
        for (slot, stride, area) in [
            (1, 3200, damage),
            (0, 1, damage),
            (0, 3200, [700, 0, 110, 1]),
        ] {
            assert!(
                frame
                    .update(
                        size,
                        &[area],
                        slot,
                        Some(stride),
                        None,
                        descriptor(),
                        |_| panic!("invalid buffer was imported")
                    )
                    .is_err()
            );
        }
        assert!(
            frame
                .update(size, &[damage], 0, None, None, None, |_| true)
                .is_err()
        );
        assert!(
            frame
                .update(size, &[damage], 0, Some(3200), None, descriptor(), |_| true)
                .unwrap()
        );
        let previous = frame.buffer().clone();
        assert!(
            !frame
                .update(size, &[damage], 1, Some(3200), None, descriptor(), |_| {
                    false
                })
                .unwrap()
        );
        assert_eq!(frame.buffer(), &previous);
    }
}
