{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{%- macro get_models_runs(days_back = 7, exclude_gannet=false) -%}
    {% set models_runs_query %}
        with model_runs as (
            select
                *,
                row_number() over (partition by unique_id order by generated_at desc) as invocations_rank_index
            from {{ ref('gannet', 'model_run_results') }}
        )

        select
            unique_id,
            invocation_id,
            name,
            schema_name as {{ gannet_cli.gn_quote_identifier('schema') }},
            status,
            case
                when status != 'success' then 0
                else round({{ gannet.gn_cast_as_numeric('execution_time') }}, 1)
            end as execution_time,
            full_refresh,
            materialization,
            case when invocations_rank_index = 1 then compiled_code else NULL end as compiled_code,
            case when invocations_rank_index = 1 then message else NULL end as message,
            generated_at
        from model_runs
        where {{ gannet.gn_datediff(gannet.gn_cast_as_timestamp('generated_at'), gannet.gn_current_timestamp(), 'day') }} < {{ days_back }}
        {% if exclude_gannet %}
          and unique_id not like 'model.gannet.%'
        {% endif %}
        order by generated_at
    {% endset %}
    {% set models_runs_agate = run_query(models_runs_query) %}
    {% do return(gannet.agate_to_dicts(models_runs_agate)) %}
{%- endmacro -%}
