select comment_id, post_id, user_id, body, created_at
from {{ ref('raw_comments') }}
