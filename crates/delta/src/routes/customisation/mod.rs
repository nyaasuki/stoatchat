use revolt_rocket_okapi::revolt_okapi::openapi3::OpenApi;
use rocket::Route;

mod badge_delete;
mod badge_edit;
mod badge_list;
mod emoji_create;
mod emoji_delete;
mod emoji_edit;
mod emoji_fetch;

pub fn routes() -> (Vec<Route>, OpenApi) {
    openapi_get_routes_spec![
        emoji_create::create_emoji,
        emoji_delete::delete_emoji,
        emoji_edit::edit_emoji,
        emoji_fetch::fetch_emoji,
        // Custom Badges (fork addition)
        badge_list::list_custom_badges,
        badge_edit::edit_custom_badge,
        badge_delete::delete_custom_badge
    ]
}
