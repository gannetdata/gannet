{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{% macro populate_model_alerts(days_back=1) %}
    {% set model_alerts = [] %}
    {% set raw_model_alerts_agate = run_query(gannet_cli.populate_model_alerts_query(days_back)) %}
    {% set raw_model_alerts = gannet.agate_to_dicts(raw_model_alerts_agate) %}
    {% for raw_model_alert in raw_model_alerts %}
        {% set status = gannet.insensitive_get_dict_value(raw_model_alert, 'status') | lower %}

        {% set model_alert_data = {
            'id': gannet.insensitive_get_dict_value(raw_model_alert, 'alert_id'),
            'model_unique_id': gannet.insensitive_get_dict_value(raw_model_alert, 'unique_id'),
            'alert_class_id': gannet.insensitive_get_dict_value(raw_model_alert, 'alert_class_id'),
            'alias': gannet.insensitive_get_dict_value(raw_model_alert, 'alias'),
            'path': gannet.insensitive_get_dict_value(raw_model_alert, 'path'),
            'original_path': gannet.insensitive_get_dict_value(raw_model_alert, 'original_path'),
            'materialization': gannet.insensitive_get_dict_value(raw_model_alert, 'materialization'),
            'detected_at': gannet.insensitive_get_dict_value(raw_model_alert, 'detected_at'),
            'database_name': gannet.insensitive_get_dict_value(raw_model_alert, 'database_name'),
            'schema_name': gannet.insensitive_get_dict_value(raw_model_alert, 'schema_name'),
            'full_refresh': gannet.insensitive_get_dict_value(raw_model_alert, 'full_refresh'),
            'message': gannet.insensitive_get_dict_value(raw_model_alert, 'message'),
            'owners': gannet.insensitive_get_dict_value(raw_model_alert, 'owners'),
            'tags': gannet.insensitive_get_dict_value(raw_model_alert, 'tags'),
            'model_meta': gannet.insensitive_get_dict_value(raw_model_alert, 'model_meta'),
            'status': status,
            'job_id': gannet.insensitive_get_dict_value(raw_model_alert, 'job_id'),
            'job_name': gannet.insensitive_get_dict_value(raw_model_alert, 'job_name'),
            'job_run_id': gannet.insensitive_get_dict_value(raw_model_alert, 'job_run_id'),
            'job_url': gannet.insensitive_get_dict_value(raw_model_alert, 'job_url'),
            'job_run_url': gannet.insensitive_get_dict_value(raw_model_alert, 'job_run_url'),
            'orchestrator': gannet.insensitive_get_dict_value(raw_model_alert, 'orchestrator')
        } %}

        {% set model_alert = gannet_cli.generate_alert_object(
            gannet.insensitive_get_dict_value(raw_model_alert, 'alert_id'),
            gannet.insensitive_get_dict_value(raw_model_alert, 'alert_class_id'),
            'model',
            gannet.insensitive_get_dict_value(raw_model_alert, 'detected_at'),
            gannet.insensitive_get_dict_value(raw_model_alert, 'created_at'),
            model_alert_data,
        ) %}
        {% do model_alerts.append(model_alert) %}
    {% endfor %}
    {% do return(model_alerts) %}
{% endmacro %}


{% macro populate_model_alerts_query(days_back=1) %}
    {% set seed_run_results_relation = gannet.get_gannet_relation('seed_run_results') -%}

    with models as (
        select * from {{ ref('gannet', 'dbt_models') }}
    ),

    snapshots_data as (
        select * from {{ ref('gannet', 'dbt_snapshots') }}
    ),

    seeds as (
        select * from {{ ref('gannet', 'dbt_seeds') }}
    ),

    dbt_invocations as (
        select * from {{ ref('gannet', 'dbt_invocations') }}
    ),

    dbt_run_results as (
        select * from {{ ref('gannet', 'dbt_run_results') }}
    ),

    artifacts_meta as (
        select unique_id, meta from models
        union all
        select unique_id, meta from snapshots_data
        union all
        select unique_id, meta from seeds
    ),

    model_run_results as (
        select * from {{ ref('model_run_results') }}
    ),

    snapshot_run_results as (
        select * from {{ ref('snapshot_run_results') }}
    ),

    {% if seed_run_results_relation -%}
    seed_run_results as (
        select * from {{ seed_run_results_relation }}
    ),
    {%- endif %}

    all_run_results as (
        {% set run_result_columns %}
            model_execution_id as alert_id,
            unique_id,
            generated_at,
            status,
            full_refresh,
            message,
            database_name,
            schema_name,
            materialization,
            tags,
            path,
            original_path,
            owner,
            alias
        {% endset -%}

        select {{ run_result_columns }} from model_run_results
        union all
        select {{ run_result_columns }} from snapshot_run_results
        {% if seed_run_results_relation -%}
        union all
        select {{ run_result_columns }} from seed_run_results
        {%- endif %}
    ),

    all_alerts as ( 
        select *
        from all_run_results
        where lower(all_run_results.status) not in ('success', 'reused')
        and {{ gannet.gn_cast_as_timestamp('all_run_results.generated_at') }} > {{ gannet.gn_timeadd('day', -1 * days_back, gannet.gn_current_timestamp()) }}
    )

    select 
        all_alerts.alert_id,
        all_alerts.unique_id,
        all_alerts.unique_id as alert_class_id,
        {{ gannet.gn_cast_as_timestamp("all_alerts.generated_at") }} as detected_at,
        {{ gannet.gn_current_timestamp() }} as created_at,
        all_alerts.database_name,
        all_alerts.materialization,
        all_alerts.path,
        all_alerts.original_path,
        all_alerts.schema_name,
        all_alerts.message,
        all_alerts.owner as owners,
        all_alerts.tags,
        all_alerts.alias,
        all_alerts.status,
        all_alerts.full_refresh,
        artifacts_meta.meta as model_meta,
        invocations.job_id,
        invocations.job_name,
        invocations.job_run_id,
        invocations.job_url,
        invocations.job_run_url,
        invocations.orchestrator
    from all_alerts
    left join artifacts_meta on all_alerts.unique_id = artifacts_meta.unique_id
    left join dbt_run_results on all_alerts.alert_id = dbt_run_results.model_execution_id
    left join dbt_invocations as invocations on dbt_run_results.invocation_id = invocations.invocation_id
    where all_alerts.alert_id not in (
        select alert_id from {{ this }}
    )
{% endmacro %}
