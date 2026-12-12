{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{% macro get_result_rows_agate(days_back, valid_ids_query = none) %}
  {% do return(adapter.dispatch('get_result_rows_agate', 'gannet_cli')(days_back, valid_ids_query)) %}
{% endmacro %}

{% macro default__get_result_rows_agate(days_back, valid_ids_query = none) %}
  {% set query %}
  select
    gannet_test_results_id,
    result_row
  from {{ ref("test_result_rows", package="gannet") }}
  where {{ gannet.gn_datediff(gannet.gn_cast_as_timestamp('detected_at'), gannet.gn_current_timestamp(), 'day') }} < {{ days_back }}
  {% if valid_ids_query %}
    and gannet_test_results_id in ({{ valid_ids_query }})
  {% endif %}
  {% endset %}
  {% set res = gannet.run_query(query) %}
  {% if not res %}
    {% do return({}) %}
  {% endif %}
  {% do return(res.group_by("gannet_test_results_id")) %}
{% endmacro %}

{% macro bigquery__get_result_rows_agate(days_back, valid_ids_query = none) %}
  {% set query %}
  select
    gannet_test_results_id,
    result_row
  from {{ ref("test_result_rows", package="gannet") }}
  where detected_at > {{ gannet.gn_timeadd('day', -1 * days_back, gannet.gn_current_timestamp()) }}
  {% if valid_ids_query %}
    and gannet_test_results_id in ({{ valid_ids_query }})
  {% endif %}
  {% endset %}
  {% set res = gannet.run_query(query) %}
  {% if not res %}
    {% do return({}) %}
  {% endif %}
  {% do return(res.group_by("gannet_test_results_id")) %}
{% endmacro %}