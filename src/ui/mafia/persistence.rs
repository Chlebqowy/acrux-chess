use super::{Setup, Speech, Table};
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{self, Write},
    path::Path,
};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(in crate::ui) enum Saved {
    Game {
        nonce: [u8; 12],
        ciphertext: Vec<u8>,
    },
    Lobby(Setup),
}

#[derive(Default)]
pub(super) struct Checkpoint {
    digest: Option<[u8; 32]>,
    pub(super) blocked: bool,
}

// Keep the local key separate so sharing tabs.json doesn't reveal roles or PINs.
fn key(dir: &Path, create: bool) -> io::Result<LessSafeKey> {
    let path = dir.join("mafia.key");
    if create && !path.try_exists()? {
        std::fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
        file.write_all(&bytes)?;
        file.persist_noclobber(&path)?;
    }
    let raw = std::fs::read(path)?;
    UnboundKey::new(&CHACHA20_POLY1305, &raw)
        .map(LessSafeKey::new)
        .map_err(|_| io::Error::other("Invalid Mafia key"))
}

impl Table {
    pub(in crate::ui) fn checkpoint(
        &mut self,
        speech: &Speech,
        dir: &Path,
        id: u64,
        saves: &mut BTreeMap<u64, Saved>,
    ) -> io::Result<()> {
        use sha2::{Digest, Sha256};
        if self.checkpoint.blocked {
            return Ok(());
        }
        if let Some(setup) = self.setup(speech) {
            self.checkpoint.digest = None;
            saves.insert(id, Saved::Lobby(setup));
            return Ok(());
        }
        let mut ciphertext =
            serde_json::to_vec(&(&*self, speech.enabled(), speech.speed, speech.volume))?;
        let digest = Sha256::digest(&ciphertext).into();
        if self.checkpoint.digest == Some(digest) {
            return Ok(());
        }
        let mut nonce = [0; 12];
        getrandom::fill(&mut nonce).map_err(|e| io::Error::other(e.to_string()))?;
        key(dir, true)?
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(id.to_le_bytes()),
                &mut ciphertext,
            )
            .map_err(|_| io::Error::other("Couldn't encrypt Mafia game"))?;
        saves.insert(id, Saved::Game { nonce, ciphertext });
        self.checkpoint.digest = Some(digest);
        Ok(())
    }

    pub(in crate::ui) fn restore_saved(
        &mut self,
        saved: &Saved,
        speech: &mut Speech,
        dir: &Path,
        id: u64,
    ) -> bool {
        match saved {
            Saved::Lobby(setup) => {
                self.restore_setup(setup, speech);
                setup.speech_on
            }
            Saved::Game { nonce, ciphertext } => {
                let mut data = ciphertext.clone();
                let decoded = key(dir, false)
                    .ok()
                    .and_then(|key| {
                        key.open_in_place(
                            Nonce::assume_unique_for_key(*nonce),
                            Aad::from(id.to_le_bytes()),
                            &mut data,
                        )
                        .ok()
                    })
                    .and_then(|bytes| {
                        serde_json::from_slice::<(Table, bool, f32, f32)>(bytes).ok()
                    });
                let Some((table, on, speed, volume)) = decoded else {
                    self.checkpoint.blocked = true;
                    return false;
                };
                *self = table;
                self.sync_human();
                speech.speed = speed;
                speech.volume = volume;
                on
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::mafia::{Phase, Role};

    #[test]
    fn restart_preserves_partial_night_and_locks_shared_seats() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let mut saves = BTreeMap::new();
        let mut speech = Speech::default();
        let mut t = Table::default();
        for p in &mut t.players {
            p.pin = "987654".into();
        }
        t.start();
        t.round = 2;
        t.blind_roles = true;
        t.players[5].dead = true;
        t.players[0].reports.push("private report".into());
        t.post(Some(Role::Mafia), None, "secret chat".into());
        t.commit_action(1, Some(2));
        t.seat = Some(0);
        t.private = true;
        t.draft = "unfinished".into();
        t.checkpoint(&speech, dir, 7, &mut saves).unwrap();
        let data = serde_json::to_string(&saves[&7]).unwrap();
        assert!(!data.contains("987654") && !data.contains("secret chat"));
        let saved = serde_json::from_str(&data).unwrap();
        t.checkpoint(&speech, dir, 7, &mut saves).unwrap();
        assert!(saves[&7] == saved);
        let mut back = Table::default();
        back.restore_saved(&saved, &mut speech, dir, 7);
        assert_eq!(back.phase, Phase::Night);
        assert_eq!(back.round, 2);
        assert!(back.blind_roles);
        assert!(back.players[5].dead && back.players[1].ready);
        assert_eq!(back.players[1].target, Some(2));
        assert_eq!(back.players[0].reports, ["private report"]);
        assert_eq!(back.messages, t.messages);
        assert!(
            back.players
                .iter()
                .zip(&t.players)
                .all(|(a, b)| a.role == b.role)
        );
        assert!(back.seat.is_none() && !back.private && back.draft.is_empty());
        back.pin = "987654".into();
        back.unlock();
        assert_eq!(back.seat, Some(0));
        std::fs::rename(dir.join("mafia.key"), dir.join("backup")).unwrap();
        let mut blocked = Table::default();
        blocked.restore_saved(&saved, &mut speech, dir, 7);
        assert!(blocked.checkpoint.blocked);
        blocked.checkpoint(&speech, dir, 7, &mut saves).unwrap();
        assert!(saves[&7] == saved);
    }
}
