{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{% macro get_latest_invocation() %}
  {% set database, schema = gannet.target_database(), target.schema %}
  {% set invocations_relation = adapter.get_relation(database, schema, 'dbt_invocations') %}
  {% if not invocations_relation %}
    {% do gannet.gn_log('') %}
    {% do return(none) %}
  {% endif %}

  {% set get_pkg_version_query %}
    {% if gannet.is_tsql() %}
    select top 1 * from {{ invocations_relation }} order by generated_at desc
    {% else %}
    select * from {{ invocations_relation }} order by generated_at desc limit 1
    {% endif %}
  {% endset %}
  {% set result = gannet.run_query(get_pkg_version_query) %}
  {% if not result %}
    {% do gannet.gn_log('') %}
    {% do return(none) %}
  {% endif %}

  {% do return(gannet.agate_to_dicts(result)) %}
{% endmacro %}
