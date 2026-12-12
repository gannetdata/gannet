{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{% macro current_tests_run_results_query(days_back = none, invocation_id = none, skip_test_result_rows = false) %}
    with gannet_test_results as (
        select * from {{ ref('gannet', 'gannet_test_results') }}
        {% if days_back %}
            where {{ gannet.gn_datediff(gannet.gn_cast_as_timestamp('detected_at'), gannet.gn_current_timestamp(), 'day') }} < {{ days_back }}
        {% endif %}
    ),

    dbt_run_results as (
        select * from {{ ref('gannet', 'dbt_run_results') }}
        {% if days_back %}
            where {{ gannet.gn_datediff(gannet.gn_cast_as_timestamp('execute_completed_at'), gannet.gn_current_timestamp(), 'day') }} < {{ days_back }}
        {% endif %}
    ),

    dbt_tests as (
        select * from {{ ref('gannet', 'dbt_tests') }}
    ),

    dbt_models as (
        select * from {{ ref('gannet', 'dbt_models') }}
    ),

    dbt_sources as (
        select * from {{ ref('gannet', 'dbt_sources') }}
    ),

    dbt_artifacts as (
        select unique_id, meta, tags, owner from dbt_models
        union all
        select unique_id, meta, tags, owner from dbt_sources
    ),

    first_time_test_occurred as (
        select 
            min(detected_at) as first_time_occurred,
            test_unique_id
        from gannet_test_results
        group by test_unique_id
    )

    select
        gannet_test_results.id,
        case
            when gannet_test_results.test_type = 'schema_change' then gannet_test_results.test_unique_id
            when dbt_tests.short_name = 'dimension_anomalies' then gannet_test_results.test_unique_id
            else {{ dbt.concat(["coalesce(gannet_test_results.test_unique_id, 'None')", "'.'", "coalesce(nullif(gannet_test_results.column_name, ''), 'None')", "'.'", "coalesce(gannet_test_results.test_sub_type, 'None')"]) }}
        end as gannet_unique_id,
        gannet_test_results.invocation_id,
        gannet_test_results.data_issue_id,
        gannet_test_results.test_execution_id,
        gannet_test_results.test_unique_id,
        gannet_test_results.model_unique_id,
        gannet_test_results.detected_at,
        gannet_test_results.database_name,
        gannet_test_results.schema_name,
        gannet_test_results.table_name,
        gannet_test_results.column_name,
        gannet_test_results.test_type,
        gannet_test_results.test_sub_type,
        gannet_test_results.test_results_description,
        gannet_test_results.owners,
        gannet_test_results.tags,
        gannet_test_results.test_results_query,
        gannet_test_results.other,
        case
            when dbt_tests.short_name is not null then dbt_tests.short_name
            else gannet_test_results.test_name
        end as test_name,
        gannet_test_results.test_params,
        gannet_test_results.severity,
        gannet_test_results.status,
        dbt_tests.short_name,
        gannet_test_results.test_alias,
        gannet_test_results.failures,
        {% if skip_test_result_rows %}null{% else %}gannet_test_results.result_rows{% endif %} as result_rows,
        dbt_tests.original_path,
        dbt_tests.meta,
        dbt_tests.description as test_description,
        dbt_tests.package_name,
        dbt_tests.tags as test_tags,
        dbt_artifacts.meta as model_meta,
        dbt_artifacts.tags as model_tags,
        dbt_artifacts.owner as model_owner,
        first_occurred.first_time_occurred as test_created_at,
        dbt_run_results.execution_time as execution_time
    from gannet_test_results
    join dbt_tests on gannet_test_results.test_unique_id = dbt_tests.unique_id
    left join first_time_test_occurred first_occurred on gannet_test_results.test_unique_id = first_occurred.test_unique_id
    left join dbt_artifacts on gannet_test_results.model_unique_id = dbt_artifacts.unique_id
    left join dbt_run_results on gannet_test_results.test_execution_id = dbt_run_results.model_execution_id
{% endmacro %}
