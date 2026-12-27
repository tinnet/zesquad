use laravel::model::model;

/// The picture of an `ArmoryRender`, cropped.
#[model]
pub struct RenderPicture {
    pub id: i64,
    pub armory_render_id: i64,
    pub png: Vec<u8>,
}
