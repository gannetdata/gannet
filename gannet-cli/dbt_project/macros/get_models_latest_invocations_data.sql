{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{% macro get_models_latest_invocations_data() %}
  {% set invocations_relation = ref("dbt_invocations", package="gannet") %}
  {% set job_url_exists = gannet.column_exists_in_relation(invocations_relation, 'job_url') %}
  {% set job_run_id_exists = gannet.column_exists_in_relation(invocations_relation, 'job_run_id') %}
  {% set job_run_url_exists = gannet.column_exists_in_relation(invocations_relation, 'job_run_url') %}

  {% set query %}
    with ordered_run_results as (
      select
        run_results.invocation_id,
        row_number() over (partition by run_results.unique_id order by run_results.generated_at desc) as {{ gannet.escape_reserved_keywords('row_number') }}
      from {{ ref("dbt_run_results", package="gannet") }} run_results
      join {{ ref("dbt_models", package="gannet") }} models on run_results.unique_id = models.unique_id
    ),

    latest_models_invocations as (
      select distinct invocation_id
      from ordered_run_results
      where {{ gannet.escape_reserved_keywords('row_number') }} = 1
    )

    select
      invocations.invocation_id,
      invocations.command,
      invocations.selected,
      invocations.full_refresh,
      {% if job_url_exists %}invocations.job_url,{% endif %}
      invocations.job_name,
      invocations.job_id,
      {% if job_run_id_exists %}invocations.job_run_id,{% endif %}
      {% if job_run_url_exists %}invocations.job_run_url,{% endif %}
      invocations.orchestrator
    from {{ invocations_relation }} invocations
    join latest_models_invocations on invocations.invocation_id = latest_models_invocations.invocation_id
  {% endset %}
  {% set result = gannet.run_query(query) %}
  {% do return(gannet.agate_to_dicts(result)) %}
{% endmacro %}
