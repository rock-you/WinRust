use super::*;

pub(super) fn ready(mut probe: impl FnMut() -> Result<Option<VolumeFs>, u32>, mut sleep: impl FnMut(Duration)) -> Result<Option<VolumeFs>, u32> {
    // Wait in the existing per-volume task. A late mount can outlast Task Scheduler's retries.
    let mut seconds = 1;
    loop {
        match probe() {
            Err(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_INVALID_DRIVE
                | ERROR_NOT_READY | ERROR_DEVICE_NOT_CONNECTED) => {
                sleep(Duration::from_secs(seconds));
                seconds = (seconds * 2).min(30);
            }
            result => return result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_late_mount_beyond_scheduler_retries() {
        for fs in [VolumeFs::Ntfs, VolumeFs::Refs] {
            let mut errors = [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_INVALID_DRIVE, ERROR_NOT_READY, ERROR_DEVICE_NOT_CONNECTED].into_iter().cycle().take(20);
            let mut delays = vec![];
            let result = ready(|| errors.next().map_or(Ok(Some(fs)), Err), |d| delays.push(d.as_secs()));
            assert_eq!(result, Ok(Some(fs)));
            assert_eq!(delays.len(), 20);
            assert_eq!(&delays[..5], &[1, 2, 4, 8, 16]);
            assert_eq!(delays[19], 30);
        }
    }

    #[test]
    fn no_wait_for_ready_unsupported_or_permanent_error() {
        for result in [Ok(Some(VolumeFs::Ntfs)), Ok(None), Err(ERROR_ACCESS_DENIED), Err(ERROR_INVALID_PARAMETER)] {
            assert_eq!(ready(|| result, |_| panic!("unexpected delay")), result);
        }
    }
}
