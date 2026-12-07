//! Consent bound to an exact checked offer, including worker handoff.
use crate::{
    VerifyError,
    recovery::{LIMIT, Offer, RecoveryError},
    verify_candidate,
    worker::WorkerFixture,
};
use std::sync::Arc;

pub struct RawOffer {
    pub manifest: Vec<u8>,
    pub signature: Vec<u8>,
    pub payload: Vec<u8>,
}

/// Identity is local to one check, even across two separate Flow instances.
#[derive(Clone)]
pub struct OfferId(Arc<()>);

impl OfferId {
    fn matches(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

pub struct Check {
    id: OfferId,
    installed_version: String,
    trusted_key: [u8; 32],
}

pub struct Completed {
    id: OfferId,
    result: Result<Option<Checked>, VerifyError>,
}

struct Checked {
    version: String,
    raw: RawOffer,
}

#[derive(Debug, PartialEq, Eq)]
pub enum StageError {
    NoConsent,
    Fixture(RecoveryError),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Status<'a> {
    Idle,
    Checking,
    Unavailable,
    Rejected(VerifyError),
    Available(&'a str),
    Approved(&'a str),
}

enum State {
    Idle,
    Checking(OfferId),
    Unavailable,
    Rejected(VerifyError),
    Available(OfferId, Checked),
    Approved(OfferId, Checked),
}

pub struct Flow {
    installed_version: String,
    trusted_key: [u8; 32],
    state: State,
}

impl Check {
    /// Suitable for a worker: no disk or network side effects.
    pub fn verify(self, offer: Option<RawOffer>) -> Completed {
        let result = offer
            .map(|raw| {
                if raw.payload.len() > LIMIT {
                    return Err(VerifyError::PayloadSize);
                }
                let verified = verify_candidate(
                    &self.installed_version,
                    &self.trusted_key,
                    &raw.manifest,
                    &raw.signature,
                    &raw.payload,
                )?;
                Ok(Checked {
                    version: verified.version().into(),
                    raw,
                })
            })
            .transpose();
        Completed {
            id: self.id,
            result,
        }
    }
}

impl Flow {
    pub fn new(installed_version: &str, trusted_key: [u8; 32]) -> Self {
        Self {
            installed_version: installed_version.into(),
            trusted_key,
            state: State::Idle,
        }
    }

    /// Starting a check invalidates the displayed offer and any prior consent.
    pub fn begin(&mut self) -> Check {
        let id = OfferId(Arc::new(()));
        self.state = State::Checking(id.clone());
        Check {
            id,
            installed_version: self.installed_version.clone(),
            trusted_key: self.trusted_key,
        }
    }

    /// Only the currently pending worker result can change the view.
    pub fn complete(&mut self, completed: Completed) -> bool {
        if !matches!(&self.state, State::Checking(id) if id.matches(&completed.id)) {
            return false;
        }
        self.state = match completed.result {
            Ok(Some(checked)) => State::Available(completed.id, checked),
            Ok(None) => State::Unavailable,
            Err(error) => State::Rejected(error),
        };
        true
    }

    pub fn status(&self) -> Status<'_> {
        match &self.state {
            State::Idle => Status::Idle,
            State::Checking(_) => Status::Checking,
            State::Unavailable => Status::Unavailable,
            State::Rejected(error) => Status::Rejected(*error),
            State::Available(_, offer) => Status::Available(&offer.version),
            State::Approved(_, offer) => Status::Approved(&offer.version),
        }
    }

    pub fn available(&self) -> Option<(&str, OfferId)> {
        let State::Available(id, offer) = &self.state else {
            return None;
        };
        Some((&offer.version, id.clone()))
    }

    pub fn approve(&mut self, id: &OfferId) -> bool {
        if !matches!(&self.state, State::Available(current, _) if current.matches(id)) {
            return false;
        }
        let State::Available(current, checked) = std::mem::replace(&mut self.state, State::Idle)
        else {
            unreachable!("the current offer was just checked")
        };
        self.state = State::Approved(current, checked);
        true
    }

    pub fn cancel(&mut self) {
        self.state = State::Idle;
    }

    /// Consumes consent once, allowing only the same owned offer to reach the
    /// temporary fixture. Call on the worker side, not a GUI event loop.
    pub fn stage(&mut self, id: &OfferId, old: &[u8]) -> Result<WorkerFixture, StageError> {
        let raw = self.take_approved(id).ok_or(StageError::NoConsent)?;
        WorkerFixture::new(
            old,
            Offer {
                installed_version: &self.installed_version,
                public_key: &self.trusted_key,
                manifest: &raw.manifest,
                signature: &raw.signature,
                payload: &raw.payload,
            },
        )
        .map_err(StageError::Fixture)
    }

    /// Once the same exact offer is approved, transfer its verified bytes to
    /// the authorized adapter. A separate process must verify them again.
    pub fn take_approved(&mut self, id: &OfferId) -> Option<RawOffer> {
        if !matches!(&self.state, State::Approved(current, _) if current.matches(id)) {
            return None;
        }
        let State::Approved(_, checked) = std::mem::replace(&mut self.state, State::Idle) else {
            unreachable!("the current approval was just checked")
        };
        Some(checked.raw)
    }
}
