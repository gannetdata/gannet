select user_id, handle, email, signed_up_at
from {{ ref('raw_users') }}
