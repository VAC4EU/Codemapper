#[derive(serde::Serialize)]
pub struct ProjectInfo {
    pub name: String,
    pub role: Option<ProjectPermission>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ProjectPermission {
    Owner,
    Editor,
    Reviewer,
}

impl ProjectPermission {
    pub fn from_char(c: &str) -> Option<Self> {
        match c.trim() {
            "O" => Some(Self::Owner),
            "E" => Some(Self::Editor),
            "R" => Some(Self::Reviewer),
            _ => None,
        }
    }

    pub fn to_char(&self) -> &'static str {
        match self {
            Self::Owner => "O",
            Self::Editor => "E",
            Self::Reviewer => "R",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        match s {
            "Owner" => Some(Self::Owner),
            "Editor" => Some(Self::Editor),
            "Reviewer" => Some(Self::Reviewer),
            _ => None,
        }
    }

    pub fn implies(&self, min: &Self) -> bool {
        use ProjectPermission::*;
        matches!(
            (self, min),
            (Owner, Owner)
                | (Owner, Editor)
                | (Owner, Reviewer)
                | (Editor, Editor)
                | (Editor, Reviewer)
                | (Reviewer, Reviewer)
        )
    }
}
