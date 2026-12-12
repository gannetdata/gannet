{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{%- macro get_test_results(days_back = 7, invocations_per_test = 720, disable_passed_test_metrics = false, skip_test_result_rows = false) -%}
    {{ return(adapter.dispatch('get_test_results', 'gannet_cli')(days_back, invocations_per_test, disable_passed_test_metrics, skip_test_result_rows)) }}
{%- endmacro -%}

{%- macro _process_raw_test_results(test_results_agate, test_result_rows_agate, gannet_tests_allowlist_status, skip_test_result_rows = false) -%}
    {% set test_results = [] %}
    {% set tests = gannet.agate_to_dicts(test_results_agate) %}

    {% set filtered_tests = [] %}
    {% for test in tests %}
        {% set test_meta = fromjson(test.meta) %}
        {% if test_meta.get("gannet", {}).get("include", true) %}
            {% do filtered_tests.append(test) %}
        {% endif %}
    {% endfor %}

    {% for test in filtered_tests %}
        {% set test_rows_sample = none %}
        {% if test.invocations_rank_index == 1 %}
            {% set test_type = test.test_type %}
            {% set test_params = fromjson(test.test_params) %}
            {% set status = test.status | lower %}

            {%- if not skip_test_result_rows and ((test_type == 'dbt_test' and status in ['fail', 'warn']) or (test_type != 'dbt_test' and status in gannet_tests_allowlist_status)) -%}
                {% set test_rows_sample = gannet_cli.get_test_rows_sample(test.result_rows, test_result_rows_agate.get(test.id)) %}
            {%- endif -%}
        {% else %}
            {% do test.update({"test_results_query": none}) %}
        {% endif %}
        {% do test.update({"sample_data": test_rows_sample}) %}
        {% do test_results.append(test) %}
    {%- endfor -%}
    {% do return(test_results) %}
{%- endmacro -%}

{%- macro default__get_test_results(days_back = 7, invocations_per_test = 720, disable_passed_test_metrics = false, skip_test_result_rows = false) -%}
    {% set gannet_tests_allowlist_status = ['fail', 'warn'] if disable_passed_test_metrics else ['fail', 'warn', 'pass']  %}
    {% set select_test_results %}
        with test_results as (
            {{ gannet_cli.current_tests_run_results_query(days_back=days_back, skip_test_result_rows=skip_test_result_rows) }}
        ),

        ordered_test_results as (
            select
                *,
                {{ gannet.gn_datediff(gannet.gn_cast_as_timestamp('detected_at'), gannet.gn_current_timestamp(), 'day') }} as days_diff,
                row_number() over (partition by gannet_unique_id order by {{gannet.gn_cast_as_timestamp('detected_at')}} desc) as invocations_rank_index
            from test_results
        )

        select
            test_results.id,
            test_results.invocation_id,
            test_results.test_execution_id,
            test_results.model_unique_id,
            test_results.test_unique_id,
            test_results.gannet_unique_id,
            {{gannet.gn_cast_as_timestamp('test_results.detected_at')}} as detected_at,
            test_results.database_name,
            test_results.schema_name,
            test_results.table_name,
            test_results.column_name,
            test_results.test_type,
            test_results.test_sub_type,
            test_results.test_results_description,
            test_results.test_description,
            test_results.original_path,
            test_results.package_name,
            test_results.owners,
            test_results.model_owner,
            test_results.tags,
            test_results.test_tags,
            test_results.model_tags,
            test_results.meta,
            test_results.model_meta,
            case when test_results.invocations_rank_index = 1 then test_results.test_results_query else NULL end as test_results_query,
            test_results.other,
            test_results.test_name,
            test_results.test_params,
            test_results.severity,
            test_results.status,
            test_results.execution_time,
            test_results.days_diff,
            test_results.invocations_rank_index,
            test_results.failures,
            test_results.result_rows
        from ordered_test_results as test_results
        where test_results.invocations_rank_index <= {{ invocations_per_test }}
        order by test_results.gannet_unique_id, test_results.invocations_rank_index desc
    {%- endset -%}

    {% set gannet_database, gannet_schema = gannet.get_package_database_and_schema() %}
    {% set ordered_test_results_relation = gannet.create_temp_table(gannet_database, gannet_schema, 'ordered_test_results', select_test_results) %}

    {% set test_results_agate_sql %}
        select * from {{ ordered_test_results_relation }}
    {% endset %}

    {% set valid_ids_query %}
        select distinct id
        from {{ ordered_test_results_relation }}
        where invocations_rank_index = 1
    {% endset %}

    {% set test_results_agate = gannet.run_query(test_results_agate_sql) %}
    {% if not skip_test_result_rows %}
        {% set test_result_rows_agate = gannet_cli.get_result_rows_agate(days_back, valid_ids_query) %}
    {% else %}
        {% set test_result_rows_agate = {} %}
    {% endif %}
    {% if not gannet.has_temp_table_support() %}
        {% do gannet.fully_drop_relation(ordered_test_results_relation) %}
    {% endif %}

    {% do return(gannet_cli._process_raw_test_results(test_results_agate, test_result_rows_agate, gannet_tests_allowlist_status, skip_test_result_rows)) %}
{%- endmacro -%}

{%- macro fabric__get_test_results(days_back = 7, invocations_per_test = 720, disable_passed_test_metrics = false, skip_test_result_rows = false) -%}
    {% set gannet_tests_allowlist_status = ['fail', 'warn'] if disable_passed_test_metrics else ['fail', 'warn', 'pass']  %}

    {% set base_query %}
        {{ gannet_cli.current_tests_run_results_query(days_back=days_back, skip_test_result_rows=skip_test_result_rows) }}
    {% endset %}

    {% set gannet_database, gannet_schema = gannet.get_package_database_and_schema() %}
    {% set base_relation = gannet.create_temp_table(gannet_database, gannet_schema, 'test_results_base', base_query) %}

    {% set select_ordered %}
        select
            *,
            {{ gannet.gn_datediff(gannet.gn_cast_as_timestamp('detected_at'), gannet.gn_current_timestamp(), 'day') }} as days_diff,
            row_number() over (partition by gannet_unique_id order by {{gannet.gn_cast_as_timestamp('detected_at')}} desc) as invocations_rank_index
        from {{ base_relation }}
    {% endset %}

    {% set ordered_relation = gannet.create_temp_table(gannet_database, gannet_schema, 'ordered_test_results', select_ordered) %}

    {% set test_results_agate_sql %}
        select *
        from {{ ordered_relation }}
        where invocations_rank_index <= {{ invocations_per_test }}
        order by gannet_unique_id, invocations_rank_index desc
    {% endset %}

    {% set valid_ids_query %}
        select distinct id
        from {{ ordered_relation }}
        where invocations_rank_index = 1
    {% endset %}

    {% set test_results_agate = gannet.run_query(test_results_agate_sql) %}
    {% if not skip_test_result_rows %}
        {% set test_result_rows_agate = gannet_cli.get_result_rows_agate(days_back, valid_ids_query) %}
    {% else %}
        {% set test_result_rows_agate = {} %}
    {% endif %}

    {% do gannet.fully_drop_relation(base_relation) %}
    {% do gannet.fully_drop_relation(ordered_relation) %}

    {% do return(gannet_cli._process_raw_test_results(test_results_agate, test_result_rows_agate, gannet_tests_allowlist_status, skip_test_result_rows)) %}
{%- endmacro -%}

{%- macro sqlserver__get_test_results(days_back = 7, invocations_per_test = 720, disable_passed_test_metrics = false, skip_test_result_rows = false) -%}
    {% do return(gannet_cli.fabric__get_test_results(days_back, invocations_per_test, disable_passed_test_metrics, skip_test_result_rows)) %}
{%- endmacro -%}

{%- macro clickhouse__get_test_results(days_back = 7, invocations_per_test = 720, disable_passed_test_metrics = false, skip_test_result_rows = false) -%}
    {% set gannet_tests_allowlist_status = ['fail', 'warn'] if disable_passed_test_metrics else ['fail', 'warn', 'pass']  %}
    {% do gannet.run_query('drop table if exists ordered_test_results') %}
    {% set create_table_query %}
    CREATE TABLE ordered_test_results (
        id String,
        invocation_id String,
        test_execution_id String,
        model_unique_id String,
        test_unique_id String,
        gannet_unique_id String,
        detected_at DateTime,
        database_name String,
        schema_name String,
        table_name String,
        column_name String,
        test_type String,
        test_sub_type String,
        test_results_description String,
        test_description String,
        original_path String,
        package_name String,
        owners String,
        model_owner String,
        tags String,
        test_tags String,
        model_tags String,
        meta String,
        model_meta String,
        test_results_query String,
        other String,
        test_name String,
        test_params String,
        severity String,
        status String,
        execution_time Float64,
        days_diff Int32,
        invocations_rank_index UInt32,
        failures Int64,
        result_rows String
    )
    ENGINE = MergeTree()
    ORDER BY (gannet_unique_id, invocations_rank_index);
    {% endset %}
    {% do gannet.run_query(create_table_query) %}
    {% set insert_query %}
    INSERT INTO ordered_test_results
    SELECT
        etr.id,
        etr.invocation_id,
        etr.test_execution_id,
        etr.model_unique_id,
        etr.test_unique_id,
        CASE
            WHEN etr.test_type = 'schema_change' THEN etr.test_unique_id
            WHEN dt.short_name = 'dimension_anomalies' THEN etr.test_unique_id
            ELSE {{ dbt.concat(["coalesce(etr.test_unique_id, 'None')", "'.'", "coalesce(nullif(etr.column_name, ''), 'None')", "'.'", "coalesce(etr.test_sub_type, 'None')"]) }}
        END AS gannet_unique_id,
        etr.detected_at,
        etr.database_name,
        etr.schema_name,
        etr.table_name,
        etr.column_name,
        etr.test_type,
        etr.test_sub_type,
        etr.test_results_description,
        dt.description AS test_description,
        dt.original_path,
        dt.package_name,
        etr.owners,
        da.owner AS model_owner,
        etr.tags,
        dt.tags AS test_tags,
        da.tags AS model_tags,
        dt.meta,
        da.meta AS model_meta,
        etr.test_results_query,
        etr.other,
        CASE
            WHEN dt.short_name IS NOT NULL THEN dt.short_name
            ELSE etr.test_name
        END AS test_name,
        etr.test_params,
        etr.severity,
        etr.status,
        drr.execution_time,
        {{ gannet.gn_datediff(gannet.gn_cast_as_timestamp('etr.detected_at'), gannet.gn_current_timestamp(), 'day') }} AS days_diff,
        ROW_NUMBER() OVER (PARTITION BY gannet_unique_id ORDER BY etr.detected_at DESC) AS invocations_rank_index,
        etr.failures,
        {% if skip_test_result_rows %}''{% else %}etr.result_rows{% endif %} AS result_rows
    FROM {{ ref('gannet', 'gannet_test_results') }} etr
    JOIN {{ ref('gannet', 'dbt_tests') }} dt ON etr.test_unique_id = dt.unique_id
    LEFT JOIN (
        SELECT
            min(detected_at) AS first_time_occurred,
            test_unique_id
        FROM {{ ref('gannet', 'gannet_test_results') }}
        GROUP BY test_unique_id
    ) first_occurred ON etr.test_unique_id = first_occurred.test_unique_id
    LEFT JOIN (
        SELECT unique_id, meta, tags, owner FROM {{ ref('gannet', 'dbt_models') }}
        UNION ALL
        SELECT unique_id, meta, tags, owner FROM {{ ref('gannet', 'dbt_sources') }}
    ) da ON etr.model_unique_id = da.unique_id
    LEFT JOIN {{ ref('gannet', 'dbt_run_results') }} drr ON etr.test_execution_id = drr.model_execution_id
    WHERE {{ gannet.gn_datediff(gannet.gn_cast_as_timestamp('etr.detected_at'), gannet.gn_current_timestamp(), 'day') }} < {{ days_back }}
    {% endset %}
    {% do gannet.run_query(insert_query) %}
    {% set gannet_database, gannet_schema = gannet.get_package_database_and_schema() %}
    {% set ordered_test_results_relation = api.Relation.create(
        database=gannet_database,
        schema=gannet_schema,
        identifier='ordered_test_results',
        type='table'
    ) %}

    {% set test_results = [] %}

    {% set test_results_agate_sql %}
        select * from {{ ordered_test_results_relation }}
    {% endset %}

    {% set valid_ids_query %}
        select distinct id
        from {{ ordered_test_results_relation }}
        where invocations_rank_index = 1
    {% endset %}

    {% set test_results_agate = gannet.run_query(test_results_agate_sql) %}
    {% if not skip_test_result_rows %}
        {% set test_result_rows_agate = gannet_cli.get_result_rows_agate(days_back, valid_ids_query) %}
    {% else %}
        {% set test_result_rows_agate = {} %}
    {% endif %}
    {% if not gannet.has_temp_table_support() %}
        {% do gannet.fully_drop_relation(ordered_test_results_relation) %}
    {% endif %}

    {% do return(gannet_cli._process_raw_test_results(test_results_agate, test_result_rows_agate, gannet_tests_allowlist_status, skip_test_result_rows)) %}
{%- endmacro -%}
