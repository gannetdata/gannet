select like_id, post_id, user_id, created_at
from {{ ref('raw_likes') }}
