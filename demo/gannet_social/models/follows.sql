select follower_id, followed_id, created_at
from {{ ref('raw_follows') }}
