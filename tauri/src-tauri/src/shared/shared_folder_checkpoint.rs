//! Shared admission and verified history for managed ANALIZ04 folders.
//! This is retention metadata. The snapshot and publication lock are unchanged.
use super::*;

const REQUIRED: &str = ".analiz-parts-retention-required";
const CONTROL: &str = ".analiz-parts-retention-control";
const LIMIT: u64 = 32 * 1024 * 1024;
const INVALID: &str = "Не удалось подтвердить контрольную запись общей F-32.";
const BUSY: &str = "Есть незавершённая публикация общей F-32. Повторите её из исходного профиля.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Proof {
    number: u64,
    digest: [u8; 32],
    parent: [u8; 32],
}

impl Proof {
    fn from_header(h: PartsHeader) -> Result<Self, String> {
        Ok(Self {
            number: h.number()?,
            digest: h.digest,
            parent: h.base_digest(),
        })
    }

    fn header(self) -> PartsHeader {
        PartsHeader::new(self.number - 1, self.parent, self.digest)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Anchor {
    folder: PathBuf,
    activation: Proof,
    reserve_verification: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Control {
    anchor: Anchor,
    archive: Vec<Proof>,
    pin: Option<Proof>,
}

fn read_checked<T: serde::de::DeserializeOwned>(file: Option<File>) -> Result<Option<T>, String> {
    let Some(mut file) = file else {
        return Ok(None);
    };
    let mut hash = [0; 32];
    file.read_exact(&mut hash).map_err(err)?;
    let mut payload = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut payload)
        .map_err(err)?;
    if payload.len() as u64 > LIMIT || <[u8; 32]>::from(Sha256::digest(&payload)) != hash {
        return Err(INVALID.into());
    }
    serde_json::from_slice(&payload).map(Some).map_err(err)
}

fn optional(path: &Path) -> Result<Option<File>, String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(err(e)),
        Ok(_) => open_regular(path).map(Some),
    }
}

fn write_checked<T: Serialize>(folder: &Path, name: &str, value: &T) -> Result<(), String> {
    let target = folder.join(name);
    let bytes = serde_json::to_vec(value).map_err(err)?;
    if bytes.len() as u64 > LIMIT {
        return Err("Достигнут предел контрольной записи общей F-32.".into());
    }
    let mut staged = NamedTempFile::new_in(folder).map_err(err)?;
    staged.write_all(&Sha256::digest(&bytes)).map_err(err)?;
    staged.write_all(&bytes).map_err(err)?;
    staged.as_file().sync_all().map_err(err)?;
    files::publish_file(staged, &target)
}

pub(super) fn read(folder: &Path) -> Result<Option<Control>, String> {
    let anchor = read_checked::<Anchor>(optional(&folder.join(REQUIRED))?)?;
    let state = read_checked::<Control>(optional(&folder.join(CONTROL))?)?;
    let state = match (anchor, state) {
        (None, None) => return Ok(None),
        (Some(anchor), Some(state)) if anchor == state.anchor => state,
        _ => return Err(INVALID.into()),
    };
    if state.anchor.folder != directory(folder)?
        || state.anchor.activation.number < 2
        || state.anchor.reserve_verification.len() != 64
        || !state
            .anchor
            .reserve_verification
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
    {
        return Err(INVALID.into());
    }
    if let Some(floor) = read_format_floor(folder)? {
        if floor != state.anchor.activation.header() {
            return Err(INVALID.into());
        }
    } else if state.pin != Some(state.anchor.activation) || !state.archive.is_empty() {
        return Err(INVALID.into());
    }
    let mut previous = state.anchor.activation;
    for &entry in &state.archive {
        if previous.number.checked_add(1) != Some(entry.number) || previous.digest != entry.parent {
            return Err(INVALID.into());
        }
        previous = entry;
    }
    if state
        .pin
        .is_some_and(|p| p != state.anchor.activation && p.number <= previous.number)
    {
        return Err(INVALID.into());
    }
    Ok(Some(state))
}

fn save(folder: &Path, state: &Control) -> Result<(), String> {
    write_checked(folder, CONTROL, state)?;
    if read(folder)?.as_ref() != Some(state) {
        return Err(INVALID.into());
    }
    Ok(())
}

impl Control {
    pub(super) fn has_pin(&self) -> bool {
        self.pin.is_some()
    }

    pub(super) fn archived(&self, generation: u64) -> Option<PartsHeader> {
        let offset = generation.checked_sub(self.anchor.activation.number.checked_add(1)?)?;
        self.archive
            .get(usize::try_from(offset).ok()?)
            .map(|entry| entry.header())
    }

    pub(super) fn allows(&self, header: Option<PartsHeader>) -> Result<(), String> {
        if self.pin == Some(publication_proof(header)?) {
            Ok(())
        } else {
            Err(BUSY.into())
        }
    }

    pub(super) fn finish(
        mut self,
        folder: &Path,
        header: Option<PartsHeader>,
    ) -> Result<(), String> {
        if self.pin == Some(publication_proof(header)?) {
            // The caller already verified the exact committed snapshot under lock.
            self.pin = None;
            save(folder, &self)?;
        }
        Ok(())
    }
}

pub(super) fn return_reserve(folder: &Path) -> Result<Option<String>, String> {
    let Some(record) = read(folder)? else {
        return Ok(None);
    };
    if record.pin.is_some() {
        return Err(BUSY.into());
    }
    Ok(Some(record.anchor.reserve_verification))
}

pub(super) fn verify_activation_reserve(
    folder: &Path,
    header: Option<PartsHeader>,
    proof: &str,
) -> Result<(), String> {
    let record = read(folder)?.ok_or(INVALID)?;
    if record.anchor.activation != publication_proof(header)?
        || record.anchor.reserve_verification != proof
    {
        return Err("Проверенная копия перед активацией F-32 изменилась.".into());
    }
    Ok(())
}

fn publication_proof(header: Option<PartsHeader>) -> Result<Proof, String> {
    Proof::from_header(header.ok_or(INVALID)?)
}

// The pending publication verifies its own snapshot and base. The control
// record only compares immutable header fields when checking or releasing a pin.
impl Publication {
    pub(super) fn acknowledged_by(&self, control: &Control) -> Result<bool, String> {
        // An absent target is admissible only if pruned with a matching proof.
        let folder = &self.folder;
        let current = head(folder)?;
        if current < self.next {
            return Ok(false);
        }
        let mut newest = open_regular(&path(folder, current))?;
        let SharedHeader::Parts(header) = SharedHeader::read(&mut newest, current)? else {
            return Err(INVALID.into());
        };
        check_parts_lineage(folder, header)?;
        header.verify_payload(&mut newest, &mut std::io::sink())?;
        if self.confirmed(&path(folder, self.next))? {
            return Ok(true);
        }
        if control.archived(self.next) == self.parts_header {
            return Ok(true);
        }
        Err("Состояние подтверждённой публикации общей F-32 неоднозначно.".into())
    }

    /// Register the exact operation after checking its durable private stage.
    pub(super) fn admit_checkpoint(
        &self,
        activation_verification: Option<&str>,
    ) -> Result<(), String> {
        let folder = &self.folder;
        if activation_verification.is_none() && read(folder)?.is_none() {
            // Existing unregistered diagnostic folders cannot be enrolled later.
            // Preserve their write/recovery path, with retention still disabled.
            return Ok(());
        }
        let _lock = lock_publication(folder)?;
        let proof = publication_proof(self.parts_header)?;
        if let Some(mut state) = read(folder)? {
            if let Some(verification) = activation_verification {
                if state.anchor.activation != proof
                    || state.anchor.reserve_verification != verification
                {
                    return Err("Проверенная копия перед активацией F-32 изменилась.".into());
                }
            }
            if state.pin == Some(proof) {
                return Ok(());
            }
            if state.pin.is_some() {
                return Err(BUSY.into());
            }
            if self.acknowledged_by(&state)? {
                return Ok(());
            }
            self.check_base()?;
            let previous = proof.number.checked_sub(1).ok_or(INVALID)?;
            check_parts_lineage(folder, verified_payload(folder, previous)?)?;
            state.pin = Some(proof);
            return save(folder, &state);
        }
        let Some(verification) = activation_verification else {
            // The existing diagnostic format remains usable without auto-retention.
            return Ok(());
        };
        if !self.activation || read_format_floor(folder)?.is_some() {
            return Err(INVALID.into());
        }
        self.check_activation_base()?;
        let anchor = Anchor {
            folder: folder.clone(),
            activation: proof,
            reserve_verification: verification.to_owned(),
        };
        // Required is permanent. Interruption between these writes is fail-closed.
        write_checked(folder, REQUIRED, &anchor)?;
        save(
            folder,
            &Control {
                anchor,
                archive: Vec::new(),
                pin: Some(proof),
            },
        )
    }
}

fn verified_payload(folder: &Path, generation: u64) -> Result<PartsHeader, String> {
    let mut file = open_regular(&path(folder, generation))?;
    let SharedHeader::Parts(h) = SharedHeader::read(&mut file, generation)? else {
        return Err(INVALID.into());
    };
    h.verify_payload(&mut file, &mut std::io::sink())?;
    Ok(h)
}

/// Must run under the existing publication lock.
pub(super) fn prune(folder: &Path, generation: u64, expected: Option<&str>) -> Result<(), String> {
    prune_with(
        folder,
        generation,
        expected,
        || Ok(()),
        || Ok(()),
        |_| Ok(()),
    )
}

fn prune_with(
    folder: &Path,
    generation: u64,
    expected: Option<&str>,
    before_checkpoint: impl FnOnce() -> Result<(), String>,
    after_checkpoint: impl FnOnce() -> Result<(), String>,
    after_delete: impl Fn(u64) -> Result<(), String>,
) -> Result<(), String> {
    let Some(mut state) = read(folder)? else {
        return Err("Для этой тестовой активации F-32 очистка недоступна.".into());
    };
    if state.pin.is_some() {
        return Err(BUSY.into());
    }
    if head_with_format(folder)? != (generation, true) {
        return Err(INVALID.into());
    }
    let current = verified_payload(folder, generation)?;
    if expected != Some(hex_digest(current.digest).as_str()) {
        return Err(INVALID.into());
    }
    check_parts_lineage(folder, current)?;

    // Keep both activation anchors. The old full ANALIZ02 payload proves the
    // verified v4 reserve; the full activation v6 stays independently readable.
    let floor = state.anchor.activation.number;
    let mut legacy = open_regular(&path(folder, floor - 1))?;
    let (digest, reset) = snapshot_header(&mut legacy, floor - 1)?;
    if digest != state.anchor.activation.parent
        || transfer_snapshot(&mut legacy, &mut std::io::sink(), reset)? != digest
    {
        return Err(INVALID.into());
    }
    if Proof::from_header(verified_payload(folder, floor)?)? != state.anchor.activation {
        return Err(INVALID.into());
    }

    let cutoff = generation.saturating_sub(RETAINED_SNAPSHOTS as u64);
    if state
        .archive
        .last()
        .is_some_and(|entry| entry.number > cutoff)
    {
        return Err(INVALID.into());
    }
    let mut remove = Vec::new();
    for n in (floor + 1)..=generation {
        let archived = state.archived(n);
        match optional(&path(folder, n))? {
            Some(_) => {
                let live = verified_payload(folder, n)?;
                if archived.is_some_and(|prev| prev != live) {
                    return Err(INVALID.into());
                }
                if n <= cutoff {
                    if archived.is_none() {
                        state.archive.push(Proof::from_header(live)?);
                    }
                    remove.push(n);
                }
            }
            None if n <= cutoff && archived.is_some() => {}
            None => return Err(INVALID.into()),
        }
    }
    if remove.is_empty() {
        return Ok(());
    }
    before_checkpoint()?;
    save(folder, &state)?;
    after_checkpoint()?;
    for n in remove {
        fs::remove_file(path(folder, n)).map_err(err)?;
        after_delete(n)?;
    }
    files::sync_directory(folder)
}

#[cfg(test)]
#[path = "tests/shared_folder_checkpoint_tests.rs"]
mod tests;
