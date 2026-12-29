//! The playing track's cover, kept for the Caelestia dashboard.

/// Bumped for each new cover in `ART_DATA`; 0 = the track has none.
pub(crate) static ART: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The cover's bytes. Never written to disk: the bar is elevated, and a link could wait at any name in %TEMP%.
pub(crate) static ART_DATA: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(Vec::new());

/// Saves the playing track's cover once per track. A player that hands it over late is asked again next time.
pub(super) fn keep(p: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties) {
    use std::sync::atomic::Ordering::Relaxed;
    static HAVE: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let key = format!("{:?}|{:?}", p.Title(), p.AlbumTitle());
    let mut have = HAVE.lock().unwrap();
    if *have == key {
        return;
    }
    let bytes = || -> windows::core::Result<Vec<u8>> {
        let stream = p.Thumbnail()?.OpenReadAsync()?.join()?;
        let size = stream.Size()?.min(8_000_000) as u32;
        let reader = windows::Storage::Streams::DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
        reader.LoadAsync(size)?.join()?;
        let mut data = vec![0; size as usize];
        reader.ReadBytes(&mut data)?;
        Ok(data)
    };
    match bytes() {
        Ok(data) if !data.is_empty() => {
            *ART_DATA.lock().unwrap_or_else(|e| e.into_inner()) = data;
            ART.store(COUNT.fetch_add(1, Relaxed) + 1, Relaxed);
            *have = key;
        }
        _ => ART.store(0, Relaxed),
    }
}
