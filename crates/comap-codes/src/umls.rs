//! The shape UMLS data takes between the RRF files and the database.

use std::collections::{HashMap, HashSet};

use strum::{EnumString, VariantNames};

#[derive(Debug, PartialEq, Eq, Hash, Clone)]
pub struct Term {
    pub str: String,
    pub tty: String,
    pub tty_class: Option<String>,
    pub suppress: Suppress,
    /// MRRANK of `tty`, 0 if MRRANK has none
    pub rank: i32,
    pub cui: String,
}

/// MRCONSO SUPPRESS. The variants are kinds of suppression, not degrees of it.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum Suppress {
    /// none of the below
    None,
    /// not obsolete, marked suppressible by an editor
    Editor,
    /// obsolete, whether the source or NLM retired it
    Obsolete,
    /// not obsolete, deemed suppressible when UMLS was inverted
    Suppressible,
}

impl Suppress {
    pub fn from_rrf(suppress: &str) -> Option<Self> {
        match suppress {
            "N" => Some(Self::None),
            "E" => Some(Self::Editor),
            "O" => Some(Self::Obsolete),
            "Y" => Some(Self::Suppressible),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "N",
            Self::Editor => "E",
            Self::Obsolete => "O",
            Self::Suppressible => "Y",
        }
    }
}

#[derive(Default, Debug, Eq, PartialEq)]
pub struct CodeInfo {
    pub terms: HashSet<Term>,
}

impl CodeInfo {
    pub fn cuis(&self) -> HashSet<&str> {
        self.terms.iter().map(|t| t.cui.as_str()).collect()
    }
}

pub struct UmlsData {
    pub code_infos: HashMap<String, CodeInfo>,
    pub relations: Vec<(String, String, RelUmls)>,
    pub parent_childs: Vec<(String, String)>,
    pub semantic_types: HashMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Copy, Hash, Eq, PartialEq, EnumString, VariantNames)]
pub enum RelUmls {
    CHD,
    PAR,
}
