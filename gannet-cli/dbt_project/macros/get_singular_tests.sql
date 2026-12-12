{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{% macro get_singular_tests() %}
    {% set get_tests_query %}
        select
          unique_id,
          name,
          original_path,
          package_name,
          tags
        from {{ ref('gannet', 'dbt_tests') }}
        where type = 'singular'
    {% endset %}
    {% set tests_agate = gannet.run_query(get_tests_query) %}
    {% do return(gannet.agate_to_dicts(tests_agate)) %}
{% endmacro %}
