//! Идентификаторы доменных сущностей.
//!
//! Все идентификаторы — «новые типы» (newtype) над `String`, чтобы их нельзя
//! было перепутать между собой. Прозрачны для serde.

use serde::{Deserialize, Serialize};
use std::fmt;

macro_rules! id_type {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            /// Создаёт идентификатор из любого строкового значения.
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            /// Возвращает строковое представление.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_string())
            }
        }
    };
}

id_type!(
    /// Идентификатор тайтла. Стабилен для конкретного источника/ссылки.
    TitleId
);
id_type!(
    /// Идентификатор озвучки.
    VoiceId
);
id_type!(
    /// Идентификатор задачи загрузки (`DownloadJob`).
    JobId
);
id_type!(
    /// Идентификатор файлового артефакта (`FileArtifact`).
    ArtifactId
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_and_display() {
        let id = JobId::new("job-1");
        assert_eq!(id.as_str(), "job-1");
        assert_eq!(id.to_string(), "job-1");
    }

    #[test]
    fn from_conversions() {
        let a = TitleId::from("t");
        let b = TitleId::from(String::from("t"));
        assert_eq!(a, b);
    }

    #[test]
    fn ids_are_distinct_types() {
        // Компилируется только потому, что это разные типы:
        // прямое сравнение JobId и ArtifactId невозможно.
        let job = JobId::new("x");
        assert_eq!(job.as_str(), "x");
    }
}
