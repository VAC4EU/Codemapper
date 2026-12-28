/// Public-facing user, safe to serialize back to clients.
#[derive(Clone, Debug, serde::Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct User {
    pub username: String,
    pub email: String,
    // Java serializes the isAdmin() getter as "admin"
    #[serde(rename = "admin")]
    pub is_admin: bool,
}

#[derive(serde::Serialize)]
pub struct UserRole {
    pub user: User,
    pub role: super::ProjectPermission,
}
