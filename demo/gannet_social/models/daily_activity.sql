with events as (
    select cast(created_at as date) as day, 'post' as kind from {{ ref('posts') }}
    union all
    select cast(created_at as date) as day, 'comment' as kind from {{ ref('comments') }}
    union all
    select cast(created_at as date) as day, 'like' as kind from {{ ref('likes') }}
)

select
    day,
    sum(case when kind = 'post' then 1 else 0 end) as posts,
    sum(case when kind = 'comment' then 1 else 0 end) as comments,
    sum(case when kind = 'like' then 1 else 0 end) as likes
from events
group by day
