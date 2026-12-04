//! Typed Ulid ids. Never a raw string at a boundary.

use ulid::Ulid;

macro_rules! ulid_id {
    ($name:ident, $doc:expr) => {
        #[doc = $doc]
        #[derive(
            Debug,
            Clone,
            Copy,
            PartialEq,
            Eq,
            PartialOrd,
            Ord,
            Hash,
            serde::Serialize,
            serde::Deserialize,
        )]
        pub struct $name(pub Ulid);

        impl $name {
            /// Fresh random id.
            #[must_use]
            pub fn new() -> Self {
                Self(Ulid::from_datetime(std::time::SystemTime::now()))
            }

            /// Nil (zero) id for tests.
            #[must_use]
            pub fn nil() -> Self {
                Self(Ulid::nil())
            }

            /// Lowercase Crockford rendering.
            #[must_use]
            pub fn as_string(&self) -> String {
                self.0.to_string().to_ascii_lowercase()
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}", self.as_string())
            }
        }

        impl std::str::FromStr for $name {
            type Err = ulid::DecodeError;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Ok(Self(Ulid::from_string(s)?))
            }
        }
    };
}

ulid_id!(PrimitiveId, "One reusable primitive (`P_i`).");
ulid_id!(TaskId, "One task run.");
ulid_id!(MessageId, "One directed primitive message.");
